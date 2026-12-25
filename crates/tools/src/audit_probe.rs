//! `tools audit-probe <data-dir> <label>...`: what a reader can do on a split page's screens, each compared with an
//! unbroken read. Labels, ids and counts only.

use std::path::Path;

use engine::{Audio, Engine, Input};
use format::exec::Exec;

use crate::archives::Archives;
use crate::engine_sweep::{Log, Measure, start};

/// Frames a voice is taken to sound for.
const VOICE: u64 = 90;
/// Waits compared after each act.
const TRAIL: usize = 6;

/// A page wait: the last message, the page's length, the letters on show and whether the text shows.
type Wait = (u32, usize, Option<std::ops::Range<usize>>, bool);

/// A store whose saves succeed: its thumbnail is a black frame.
pub fn store() -> saves::slot::Memory {
    saves::slot::Memory {
        frame: Some(saves::slot::Thumbnail::scaled(
            960,
            544,
            &vec![0; 960 * 544 * 4],
        )),
        ..Default::default()
    }
}

struct Probe<'a> {
    exec: &'a Exec,
    archives: &'a Archives,
    engine: Engine<'a>,
    log: Log,
    pictures: Measure<'a>,
    store: saves::slot::Memory,
    voice_until: u64,
}

impl<'a> Probe<'a> {
    fn new(exec: &'a Exec, archives: &'a Archives, label: &str) -> Result<Self, String> {
        let mut log = Log::default();
        log.through = true;
        label.clone_into(&mut log.target);
        Ok(Self {
            exec,
            archives,
            engine: start(exec, archives, label, false)?,
            log,
            pictures: Measure::new(archives),
            store: store(),
            voice_until: 0,
        })
    }

    fn loaded(&self, save: &saves::Save) -> Result<Self, String> {
        let mut probe = Self::new(self.exec, self.archives, "r_1")?;
        probe.step()?;
        probe.engine.load(save.clone(), &mut probe.pictures)?;
        // Its black and its fades over.
        probe.steps(90)?;
        Ok(probe)
    }

    fn step(&mut self) -> Result<(), String> {
        self.engine.sounding.voice = self.engine.frame < self.voice_until;
        self.engine.step(&mut self.log, &mut self.pictures)?;
        self.engine.file_io(&mut self.store, &mut self.pictures);
        for audio in self.engine.audio.drain(..) {
            match audio {
                Audio::Voice { .. } => self.voice_until = self.engine.frame + VOICE,
                Audio::VoiceStop { .. } => self.voice_until = 0,
                _ => {}
            }
        }
        self.engine.pages.clear();
        Ok(())
    }

    fn steps(&mut self, frames: u64) -> Result<(), String> {
        (0..frames).try_for_each(|_| self.step())
    }

    fn input(&mut self, input: Input) -> Result<(), String> {
        self.engine.input(input, &mut self.log)
    }

    fn wait(&self) -> Wait {
        let page = self.engine.shown().messages;
        (
            page.last().copied().unwrap_or(0),
            page.len(),
            self.engine.screen(),
            self.engine.text_alpha() > 0.99,
        )
    }

    fn is_cut(&self) -> bool {
        self.engine
            .save()
            .is_ok_and(|save| save.reveal[0] < save.reveal[1])
    }

    /// Runs to the next settled page wait: false at a choice, the title or after too long.
    fn settle(&mut self) -> Result<bool, String> {
        for _ in 0..3_000 {
            if self.engine.choice().is_some() || self.engine.title.is_some() {
                return Ok(false);
            }
            if self.engine.save().is_ok() && !self.engine.shown().messages.is_empty() {
                // Its window fade over.
                self.steps(12)?;
                return Ok(self.engine.save().is_ok());
            }
            self.step()?;
        }
        Ok(false)
    }

    fn turn(&mut self) -> Result<bool, String> {
        self.input(Input::Confirm)?;
        self.steps(2)?;
        self.settle()
    }

    fn trail(&mut self) -> Result<Vec<Wait>, String> {
        let mut trail = Vec::new();
        while trail.len() < TRAIL {
            trail.push(self.wait());
            if !self.turn()? {
                break;
            }
        }
        Ok(trail)
    }
}

fn compare(what: &str, got: &[Wait], want: &[Wait]) {
    let shared = got.len().min(want.len());
    if shared > 0 && got[..shared] == want[..shared] {
        println!("  {what}: same over {shared} waits");
    } else {
        println!("  {what}: DIFFERS\n    got  {got:?}\n    want {want:?}");
    }
}

fn acts(probe: &Probe, save: &saves::Save, want: &[Wait]) -> Result<(), String> {
    let open_close: [(&str, &[Input]); 6] = [
        ("nothing", &[]),
        ("hide", &[Input::Hide, Input::Hide]),
        ("menu", &[Input::Menu, Input::Cancel]),
        ("backlog", &[Input::Back, Input::Cancel]),
        ("voice", &[Input::Voice]),
        ("hide, confirm", &[Input::Hide, Input::Confirm]),
    ];
    for (what, inputs) in open_close {
        let mut probe = probe.loaded(save)?;
        probe.settle()?;
        for &input in inputs {
            probe.input(input)?;
            for _ in 0..40 {
                if probe.engine.backlog_wanted().is_some() {
                    show_backlog(&mut probe.engine);
                }
                probe.step()?;
            }
        }
        compare(what, &probe.trail()?, want);
    }
    for (key, value) in [
        ("MessageOpacity", "0"),
        ("OpenFace", "FALSE"),
        ("EnableReadColor", "TRUE"),
        ("MessageSpeed", "9"),
        ("MessageSpeed", "1"),
    ] {
        let mut probe = probe.loaded(save)?;
        probe.settle()?;
        probe.engine.set_config(key, value.to_owned());
        compare(&format!("{key}={value}"), &probe.trail()?, want);
    }
    Ok(())
}

fn show_backlog(engine: &mut Engine) {
    let Some(count) = engine.backlog_wanted().map(|entries| entries.len()) else {
        return;
    };
    engine.show_backlog(
        &vec![100.0; count],
        &vec![Vec::new(); count],
        &vec![Vec::new(); count],
        0,
    );
}

/// The skip tapped on, left `frames`, tapped off: where the read then stands.
fn skipped(
    probe: &Probe,
    save: &saves::Save,
    all: bool,
    high: bool,
    auto: bool,
) -> Result<(), String> {
    for frames in [1, 2, 5, 30] {
        let mut probe = probe.loaded(save)?;
        probe.settle()?;
        if all {
            probe.engine.set_config("SkipMode", "all".to_owned());
        }
        probe.engine.set_config(
            "SkipSpeedHigh",
            if high { "TRUE" } else { "FALSE" }.to_owned(),
        );
        let from = probe.wait();
        if auto {
            probe.input(Input::Auto)?;
        }
        probe.engine.skip.held = true;
        probe.step()?;
        probe.engine.skip.held = false;
        probe.steps(frames)?;
        let on = probe.engine.skip.on;
        probe.engine.skip.on = false;
        let settled = probe.settle()?;
        println!(
            "  skip all={all} high={high} auto={auto} {frames} frames: {:?} -> {:?} skip on {on} auto {} settled {settled} cut {}",
            from,
            probe.wait(),
            probe.engine.auto.on,
            probe.is_cut()
        );
    }
    Ok(())
}

/// Auto with Config's `autovoice` off, stopped in the middle of the page.
fn voice_only(exec: &Exec, archives: &Archives, label: &str) -> Result<(), String> {
    for (key, nth) in [Input::Cancel, Input::Auto]
        .into_iter()
        .flat_map(|key| (0..4).map(move |nth| (key, nth)))
    {
        let mut hidden_waits = 0;
        let mut probe = Probe::new(exec, archives, label)?;
        probe.engine.set_config("IsAutoMSG", "FALSE".to_owned());
        probe.engine.auto.on = true;
        for _ in 0..20_000 {
            probe.step()?;
            if probe.voice_until > probe.engine.frame && probe.settle()? && !probe.wait().3 {
                if hidden_waits == nth {
                    break;
                }
                hidden_waits += 1;
                probe.steps(VOICE)?;
            }
        }
        let hidden = probe.wait();
        probe.input(key)?;
        probe.steps(60)?;
        let after = probe.wait();
        let went_on = probe.turn()?;
        println!(
            "  autovoice off, auto stopped by {key:?}: before {hidden:?} after {after:?} auto {} next({went_on}) {:?}",
            probe.engine.auto.on,
            probe.wait()
        );
    }
    Ok(())
}

/// Reads on from `label` by Confirm or by auto, taking each choice's first option: every wait it stood at.
fn read_on(
    exec: &Exec,
    archives: &Archives,
    label: &str,
    auto: bool,
    most: usize,
) -> Result<Vec<Wait>, String> {
    let mut probe = Probe::new(exec, archives, label)?;
    probe.engine.auto.on = auto;
    let mut waits: Vec<Wait> = Vec::new();
    let mut choices = 0;
    let mut stood = 0;
    while waits.len() < most && probe.engine.title.is_none() && stood < 6_000 {
        if let Some(&first) = probe.engine.choice().and_then(<[u32]>::first) {
            choices += 1;
            let wait = probe.wait();
            println!(
                "  {label} auto {auto}: choice after {} waits, on {wait:?}",
                waits.len()
            );
            probe.engine.answer(first, &mut probe.log)?;
        }
        if std::env::var("PROBE_MSG").is_ok_and(|msg| msg == probe.wait().0.to_string()) {
            println!(
                "    f {} {:?} save {:?} voice {}",
                probe.engine.frame,
                probe.wait(),
                probe.engine.save().map(|save| save.reveal).ok(),
                probe.engine.sounding.voice
            );
        }
        if probe.engine.save().is_ok() && !probe.engine.shown().messages.is_empty() {
            let wait = probe.wait();
            if waits.last() != Some(&wait) && (wait.3 || stood > 60) {
                waits.push(wait);
                stood = 0;
            }
            if !auto {
                probe.input(Input::Confirm)?;
            }
        }
        stood += 1;
        probe.step()?;
    }
    let hidden = waits.iter().filter(|wait| !wait.3).count();
    println!(
        "  {label} auto {auto}: {} waits, {hidden} hidden, {choices} choices, frame {}, stood {stood}",
        waits.len(),
        probe.engine.frame
    );
    Ok(waits)
}

/// Screens that skip letters: a page's first screen past its start, or one that does not start where the last ended.
fn gaps(waits: &[Wait]) -> Vec<&Wait> {
    let mut last: Option<&Wait> = None;
    let mut found = Vec::new();
    for wait in waits {
        if let Some(screen) = &wait.2 {
            let same = last.filter(|last| last.0 == wait.0 && last.1 == wait.1);
            let expected = same.and_then(|last| last.2.as_ref());
            let fits = expected.map_or(screen.start == 0 || wait.1 > 1, |before| {
                let next = before.end;
                before == screen || screen.start == next
            });
            if !fits {
                found.push(wait);
            }
        }
        last = Some(wait);
    }
    found
}

pub fn reads(data_dir: &Path, labels: &[String]) -> Result<(), String> {
    let archives = Archives::open(data_dir)?;
    let exec = archives.script()?;
    for label in labels {
        let by_hand = read_on(&exec, &archives, label, false, 1_500)?;
        let by_auto = read_on(&exec, &archives, label, true, 1_500)?;
        let screens = by_hand
            .iter()
            .filter(|wait| wait.2.as_ref().is_some_and(|screen| screen.start > 0))
            .count();
        println!(
            "  {label}: {screens} waits on a later screen; gaps by hand {:?}, by auto {:?}",
            gaps(&by_hand),
            gaps(&by_auto)
        );
        match by_hand
            .iter()
            .zip(&by_auto)
            .position(|(hand, auto)| hand != auto)
        {
            None => println!(
                "  {label}: auto as by hand over {} waits",
                by_hand.len().min(by_auto.len())
            ),
            Some(at) => println!(
                "  {label}: wait {at} hand {:?} auto {:?}",
                by_hand[at], by_auto[at]
            ),
        }
    }
    Ok(())
}

/// The Vita's R tapped twice in the story, with the inputs `vita-app`'s `inputs` sends for it, and with `Skip` alone.
fn skip_button(exec: &Exec, archives: &Archives) -> Result<(), String> {
    for inputs in [&[Input::Skip, Input::PageNext][..], &[Input::Skip][..]] {
        for high in ["FALSE", "TRUE"] {
            let mut probe = Probe::new(exec, archives, "r_1")?;
            probe.engine.pad = engine::Pad::Vita;
            probe.engine.set_config("SkipMode", "all".to_owned());
            probe.engine.set_config("SkipSpeedHigh", high.to_owned());
            probe.settle()?;
            let mut states = Vec::new();
            for _ in 0..4 {
                for &input in inputs {
                    probe.input(input)?;
                }
                for held in [true, true, true, false] {
                    probe.engine.skip.held = held;
                    probe.step()?;
                }
                states.push((probe.engine.skip.on, probe.wait().0));
                probe.steps(6)?;
            }
            println!(
                "  R as {inputs:?}, high {high}: after each tap (skip on, message) {states:?}"
            );
        }
    }
    Ok(())
}

/// The d-pad's Right pressed and held, its repeats coming every `every` frames after `first`.
fn right_held(exec: &Exec, archives: &Archives) -> Result<(), String> {
    let mut probe = Probe::new(exec, archives, "r_1")?;
    probe.engine.pad = engine::Pad::Vita;
    probe.engine.set_config("SkipMode", "all".to_owned());
    probe.settle()?;
    let mut states = Vec::new();
    for at in 0..8 {
        probe.input(Input::Right)?;
        probe.steps(if at == 0 { 15 } else { 4 })?;
        states.push((probe.engine.skip.on, probe.wait().0));
    }
    println!("  Right held: skip after each repeat {states:?}");
    Ok(())
}

/// Extra opened from the title, a movie played from its tab and left, Extra closed: the sounds before and after.
fn extra_movie(exec: &Exec, archives: &Archives) -> Result<(), String> {
    for (leave, frames) in [
        (Input::Cancel, 5),
        (Input::Cancel, 60),
        (Input::Skip, 60),
        (Input::Confirm, 60),
    ] {
        let mut engine = start(exec, archives, "", false)?;
        let (gallery, _) =
            engine::extra::Gallery::read(|path| archives.exists(path), |path| archives.read(path));
        engine.run.gallery = gallery;
        engine.run.jump = None;
        engine.load_global(&crate::global_save::bytes(true))?;
        for name in engine.run.gallery.movies.clone() {
            engine.mark_gallery_seen(&name);
        }
        let (mut log, mut pictures) = (Log::default(), Measure::new(archives));
        let mut heard: Vec<(u64, String)> = Vec::new();
        let mut go = |engine: &mut Engine, log: &mut Log, frames: u64| -> Result<(), String> {
            for _ in 0..frames {
                engine.step(log, &mut pictures)?;
                for audio in engine.audio.drain(..) {
                    match audio {
                        Audio::Music { src, .. } => {
                            heard.push((engine.frame, format!("music {}", src.is_some())));
                        }
                        Audio::MusicStop { .. } => heard.push((engine.frame, "stop".to_owned())),
                        _ => {}
                    }
                }
            }
            Ok(())
        };
        go(&mut engine, &mut log, 900)?;
        let mut seen = Vec::new();
        for id in ["extra_btn", "tab_movie_opt", "tile0", "leave", "close_btn"] {
            if id == "leave" {
                engine.input(leave, &mut log)?;
            } else {
                let targets = engine.tap_targets();
                let place = targets.1.iter().find(|(target, _)| target == id);
                seen.push(format!(
                    "{} {} {id} {}",
                    engine.frame,
                    targets.0,
                    place.is_some()
                ));
                if let Some(&(_, [left, top, right, bottom])) = place {
                    engine.input(
                        Input::Tap {
                            x: f32::midpoint(left, right),
                            y: f32::midpoint(top, bottom),
                        },
                        &mut log,
                    )?;
                } else {
                    seen.push(format!(
                        "{:?}",
                        targets
                            .1
                            .iter()
                            .map(|(id, _)| id.as_str())
                            .collect::<Vec<_>>()
                    ));
                }
            }
            go(
                &mut engine,
                &mut log,
                if id == "tile0" { frames } else { 90 },
            )?;
        }
        go(&mut engine, &mut log, 200)?;
        println!(
            "  leave {leave:?} after {frames}: {seen:?}; title {} screen {}; {heard:?}",
            engine.title.is_some(),
            engine.tap_targets().0
        );
    }
    Ok(())
}

/// `r_3v2` played with each route picked at New Game and each of its options: the route labels it then enters.
fn kasumi_lock(exec: &Exec, archives: &Archives) -> Result<(), String> {
    let route_at = exec
        .variables
        .iter()
        .find(|variable| variable.name == "route")
        .ok_or("no route")?
        .address as usize;
    for option in 0..2 {
        for route in 0..=4u8 {
            let mut probe = Probe::new(exec, archives, "r_3v2")?;
            probe.engine.set_config("SkipMode", "all".to_owned());
            probe.engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
            probe.settle()?;
            let mut save = probe.engine.save()?;
            save.vm.memory[route_at] = route;
            let mut probe = Probe::new(exec, archives, "r_3v2")?;
            let flags = ["g_pro", "g_ex", "g_ma"].map(str::to_owned);
            probe
                .engine
                .load_global(&crate::global_save::flags(&flags))?;
            probe.step()?;
            probe.engine.load(save, &mut probe.pictures)?;
            probe.steps(90)?;
            probe.log.entered = true;
            probe.engine.set_config("SkipMode", "all".to_owned());
            probe.engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
            probe.engine.skip.held = true;
            let mut picks = Vec::new();
            for _ in 0..60_000 {
                if let Some(enabled) = probe.engine.choice().map(<[u32]>::to_vec) {
                    let at = if picks.is_empty() { option } else { 0 };
                    let pick = enabled[at.min(enabled.len() - 1)];
                    picks.push((probe.log.labels.last().cloned(), enabled.len(), pick));
                    probe.engine.answer(pick, &mut probe.log)?;
                }
                probe.step()?;
                if probe.engine.title.is_some()
                    || probe.log.labels.iter().any(|label| {
                        label.starts_with("ka_8")
                            || label.starts_with("ke_8")
                            || label.starts_with("ma_8")
                            || label.starts_with("re_8")
                    })
                {
                    break;
                }
            }
            let kept: Vec<&String> = probe
                .log
                .labels
                .iter()
                .filter(|label| {
                    label.starts_with("r_6_6_q")
                        || label.starts_with("r_6_6_s")
                        || label.contains("_7k2")
                        || label.contains("_7m")
                        || label.contains("_8")
                })
                .collect();
            println!("  r_3v2 option {option} route {route}: picks {picks:?}, {kept:?}");
        }
    }
    Ok(())
}

/// A quick save on `save`'s page, a high skip, the menu's quick load at once: where the read then stands.
fn quick_load(probe: &Probe, save: &saves::Save, want: &[Wait]) -> Result<(), String> {
    for frames in [1, 3, 10] {
        let mut probe = probe.loaded(save)?;
        probe.settle()?;
        probe.engine.set_config("SkipMode", "all".to_owned());
        probe.engine.set_config("SkipSpeedHigh", "TRUE".to_owned());
        let mut pressed = Vec::new();
        for id in ["qsave_btn", "qload_btn"] {
            for _ in 0..60 {
                probe.input(Input::Menu)?;
                probe.steps(20)?;
                if probe
                    .engine
                    .tap_targets()
                    .1
                    .iter()
                    .any(|(target, _)| target == id)
                {
                    break;
                }
            }
            let place = probe
                .engine
                .tap_targets()
                .1
                .into_iter()
                .find(|(target, _)| target == id);
            if let Some((_, [left, top, right, bottom])) = place {
                pressed.push(id);
                probe.input(Input::Tap {
                    x: f32::midpoint(left, right),
                    y: f32::midpoint(top, bottom),
                })?;
            }
            probe.steps(20)?;
            let targets = probe.engine.tap_targets();
            println!(
                "  after {id}: {} {:?}",
                targets.0,
                targets.1.iter().map(|(id, _)| id).collect::<Vec<_>>()
            );
            let yes = targets
                .1
                .into_iter()
                .find(|(target, _)| target.contains("yes"));
            if let Some((_, [left, top, right, bottom])) = yes {
                probe.input(Input::Tap {
                    x: f32::midpoint(left, right),
                    y: f32::midpoint(top, bottom),
                })?;
            } else if probe.engine.in_a_screen() {
                probe.input(Input::Confirm)?;
            }
            probe.steps(40)?;
            if id == "qsave_btn" {
                probe.engine.skip.held = true;
                probe.steps(frames)?;
                probe.engine.skip.held = false;
            }
        }
        println!(
            "  missing: {:?}, store holds a quick slot {:?}",
            probe
                .engine
                .run
                .missing
                .last()
                .map(|(_, what)| what.chars().take(120).collect::<String>()),
            saves::slot::newest(&probe.store, saves::slot::Kind::Quick).map(|slot| slot.is_some())
        );
        probe.steps(120)?;
        compare(
            &format!(
                "quick load {frames} frames into a high skip, pressed {pressed:?}, skip {}",
                probe.engine.skip.on
            ),
            &probe.trail()?,
            want,
        );
    }
    Ok(())
}

pub fn run(data_dir: &Path, labels: &[String]) -> Result<(), String> {
    if labels.first().is_some_and(|first| first == "--read") {
        return reads(data_dir, &labels[1..]);
    }
    let archives = Archives::open(data_dir)?;
    let exec = archives.script()?;
    if labels.first().is_some_and(|first| first == "--extra") {
        return extra_movie(&exec, &archives);
    }
    if labels.first().is_some_and(|first| first == "--r") {
        right_held(&exec, &archives)?;
        return skip_button(&exec, &archives);
    }
    if labels.is_empty() {
        return kasumi_lock(&exec, &archives);
    }
    for label in labels {
        let mut probe = Probe::new(&exec, &archives, label)?;
        let mut waits = 0;
        let mut going = probe.settle()?;
        while going && !probe.is_cut() && waits < 400 {
            waits += 1;
            going = probe.turn()?;
        }
        println!(
            "{label}: {waits} waits, cut page {} {:?}",
            probe.is_cut(),
            probe.wait()
        );
        if !probe.is_cut() {
            continue;
        }
        let first = probe.engine.save()?;
        probe.turn()?;
        let second = probe.engine.save()?;
        let want = probe.trail()?;
        let mut again = probe.loaded(&first)?;
        again.settle()?;
        let trail = again.trail()?;
        compare(
            "saved on the first screen",
            trail.get(1..).unwrap_or_default(),
            &want,
        );
        acts(&probe, &second, &want)?;
        quick_load(&probe, &second, &want)?;
        for (all, high, auto) in [
            (true, false, false),
            (true, true, false),
            (false, false, false),
            (true, true, true),
        ] {
            skipped(&probe, &first, all, high, auto)?;
        }
        voice_only(&exec, &archives, label)?;
    }
    Ok(())
}
