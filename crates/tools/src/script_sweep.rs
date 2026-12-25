//! `tools script-sweep <data-dir> <out.txt>`: runs marie's natives over the whole script headless and counts every
//! tag, message code and native they do not take. It never prints game text.
//!
//! The label walk starts at every named label with every global at 0. The play walk starts at the title and keeps its
//! variables, so it finds a lower bound of what play reaches. Both take every enabled option at each choice.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use format::exec::Exec;
use install::walk::{Cuts, Walk, Walks, Watch, named_labels};
use natives::{Natives, Wait};
use trace::{Event, Sink};

type Gap = (String, String);

/// The time an untimed wait stands for, longer than any effect fade.
const BREAK_MS: u64 = 1_000_000;
/// The PC fades the effect before a new one over this time.
const EFFECT_CUT_MS: u64 = 300;

/// Finds a third effect inside a set-aside effect's fade. Marie keeps two effect lanes, the PC a growing list. `loose`
/// counts only key waits as a break, `strict` every untimed wait.
#[derive(Clone, Default)]
struct EffectClock {
    loose: u64,
    strict: u64,
    sounding: bool,
    aside: Option<(u64, u64)>,
    track_steady_at: Option<u64>,
    track_aside: Option<u64>,
    track_src: Option<String>,
    char_ends_at: Option<u64>,
    se_stop_ends_at: Option<u64>,
    filters: [bool; 2],
    sounds: [bool; 3],
}

const SAVE_WAITS: [&str; 6] = [
    "reader wait while a char crossfade runs",
    "reader wait while a picture filter is set",
    "reader wait while a sestop fade runs",
    "reader wait with music, a looping effect and a voice",
    "reader wait with music, a looping effect and a filter",
    "reader wait with no music and no looping effect",
];

#[derive(Debug, PartialEq, Eq)]
enum TrackStart {
    OverSteady,
    /// The PC stops a track started again at once and plays it from the start, with no fade.
    Restart,
    OverFading {
        third: bool,
    },
}

impl EffectClock {
    fn stand_change(&mut self, command: &natives::Command) {
        match command {
            natives::Command::Char { ms, .. } if *ms > 0 => {
                self.char_ends_at = Some(self.strict + u64::from(*ms));
            }
            natives::Command::SeStop { ms } if *ms > 0 => {
                self.se_stop_ends_at = Some(self.strict + u64::from(*ms));
                self.sounds[1] = false;
            }
            natives::Command::SeStop { .. } => self.sounds[1] = false,
            natives::Command::Filter { character, text } => {
                self.filters[usize::from(*character)] = !text.is_empty();
            }
            natives::Command::Sound { src: Some(_), .. } => self.sounds[0] = true,
            natives::Command::MusicStop { .. } => self.sounds[0] = false,
            natives::Command::Se { looping, .. } => self.sounds[1] = *looping,
            natives::Command::Voice { .. } => self.sounds[2] = true,
            _ => {}
        }
    }

    fn wait(&mut self, wait: &Wait) -> [bool; SAVE_WAITS.len()] {
        let running = |end: Option<u64>| end.is_some_and(|end| end > self.strict);
        let key = *wait == Wait::Key;
        let stands = [
            key && running(self.char_ends_at),
            key && self.filters.contains(&true),
            key && running(self.se_stop_ends_at),
            key && self.sounds == [true; 3],
            key && self.sounds[..2] == [true; 2] && self.filters.contains(&true),
            key && self.sounds[..2] == [false; 2],
        ];
        if key {
            self.sounds[2] = false;
        }
        match *wait {
            Wait::Time(ms) => {
                self.loose += u64::from(ms);
                self.strict += u64::from(ms);
            }
            Wait::Key => {
                self.loose += BREAK_MS;
                self.strict += BREAK_MS;
            }
            _ => self.strict += BREAK_MS,
        }
        stands
    }

    fn take(&mut self, command: &natives::Command) -> Option<[u64; 2]> {
        match command {
            natives::Command::Se { cut_ms, .. } => {
                let cuts = *cut_ms > 0 && self.sounding;
                self.sounding = true;
                if !cuts {
                    return None;
                }
                let since = self.aside.map_or([BREAK_MS; 2], |(loose, strict)| {
                    [self.loose - loose, self.strict - strict]
                });
                self.aside = Some((self.loose, self.strict));
                Some(since)
            }
            natives::Command::SeStop { ms: 0 } => {
                self.sounding = false;
                None
            }
            _ => None,
        }
    }

    /// The loose clock counts transitions as 0 ms, so the `OverSteady` count is a lower bound.
    fn track(&mut self, command: &natives::Command) -> Option<TrackStart> {
        let fade_ms = |fade: f32| {
            let millis =
                std::time::Duration::try_from_secs_f32(fade).map_or(0, |fade| fade.as_millis());
            u64::try_from(millis).unwrap_or(u64::MAX)
        };
        match command {
            natives::Command::Sound {
                src: Some(src),
                fade,
                ..
            } => {
                let before = self.track_src.replace(src.clone());
                let playing = self.track_steady_at.replace(self.loose + fade_ms(*fade))?;
                if before.as_ref() == Some(src) {
                    return Some(TrackStart::Restart);
                }
                let third = self
                    .track_aside
                    .is_some_and(|aside| self.loose - aside < EFFECT_CUT_MS);
                if self.loose < playing || third {
                    return Some(TrackStart::OverFading { third });
                }
                self.track_aside = Some(self.loose);
                Some(TrackStart::OverSteady)
            }
            natives::Command::Sound {
                src: None, fade, ..
            } => {
                if let Some(steady_at) = &mut self.track_steady_at {
                    *steady_at = self.loose + fade_ms(*fade);
                }
                None
            }
            natives::Command::MusicStop { .. } => {
                self.track_steady_at = None;
                self.track_src = None;
                None
            }
            _ => None,
        }
    }
}

#[derive(Default)]
struct Tally {
    label: String,
    gaps: BTreeMap<Gap, BTreeMap<String, u64>>,
    asked: crate::script_assets::Asked,
    /// Label -> effects that crowd a fading effect, `[loose, strict]`.
    crowded: BTreeMap<String, [u64; 2]>,
    /// Label -> starts `[over a steady track, over a fading one, inside a set-aside track's fade, of the playing
    /// track]`.
    tracks: BTreeMap<String, [u64; 4]>,
    asides: u64,
    closest: Option<u64>,
    rare: BTreeMap<String, [u64; RARE.len()]>,
    waits: u32,
    /// [`SAVE_WAITS`] name -> label -> the fewest key waits before one that stands in it.
    save_waits: BTreeMap<&'static str, BTreeMap<String, u32>>,
    shakes: BTreeMap<String, BTreeMap<String, u64>>,
    block: Option<Vec<String>>,
    blocks: BTreeMap<String, BTreeMap<String, u64>>,
}

const RARE: [&str; 8] = [
    "layerwait",
    "cg msg-hide",
    "window hide",
    "char fade",
    "layer tween",
    "ef",
    "shake",
    "voice",
];
/// About a minute of skip at the PC's speeds.
const EARLY_WAITS: u32 = 60;

impl Tally {
    fn track(&mut self, start: &TrackStart) {
        let counts = self.tracks.entry(self.label.clone()).or_default();
        match *start {
            TrackStart::OverSteady => counts[0] += 1,
            TrackStart::Restart => counts[3] += 1,
            TrackStart::OverFading { third } => {
                counts[1] += 1;
                counts[2] += u64::from(third);
            }
        }
    }

    fn key_wait(&mut self, stands: [bool; SAVE_WAITS.len()]) {
        self.waits += 1;
        for (name, _) in SAVE_WAITS.iter().zip(stands).filter(|(_, stands)| *stands) {
            let first = self
                .save_waits
                .entry(name)
                .or_default()
                .entry(self.label.clone())
                .or_insert(self.waits);
            *first = (*first).min(self.waits);
            self.event(&Event::Unknown { kind: "save", name });
        }
        if let Some(block) = &mut self.block {
            block.push("(key wait)".to_owned());
        }
    }

    fn ask(&mut self, command: &natives::Command) {
        for asked in crate::script_assets::requests(command) {
            *self
                .asked
                .entry(asked)
                .or_default()
                .entry(self.label.clone())
                .or_default() += 1;
        }
    }

    fn rare(&mut self, kind: usize) {
        if self.waits < EARLY_WAITS {
            self.rare.entry(self.label.clone()).or_default()[kind] += 1;
        }
    }

    fn shake(&mut self, command: &natives::Command) {
        let natives::Command::Shake {
            amplitude,
            ms,
            vertical,
            looping,
        } = command
        else {
            return;
        };
        let kind = match (*vertical, *looping) {
            (true, false) => "shake",
            (false, false) => "hshake",
            (true, true) => "shakeloop",
            (false, true) => "hshakeloop",
        };
        *self
            .shakes
            .entry(format!("{kind} amp={amplitude} ms={ms}"))
            .or_default()
            .entry(self.label.clone())
            .or_default() += 1;
    }

    fn rare_command(&mut self, command: &natives::Command) {
        if let Some(kind) = rare_kind(command) {
            self.rare(kind);
        }
    }
}

const fn rare_kind(command: &natives::Command) -> Option<usize> {
    use natives::Command;
    match command {
        Command::Cg { hide: true, ms, .. } if *ms > 0 => Some(1),
        Command::MessageFrame {
            visible: Some(false),
            ..
        } => Some(2),
        Command::Char { ms, .. } if *ms > 0 => Some(3),
        Command::Layer { ms, .. } if *ms > 0 => Some(4),
        Command::Effect { .. } => Some(5),
        Command::Shake { .. } => Some(6),
        Command::Voice { .. } => Some(7),
        _ => None,
    }
}

impl Sink for Tally {
    fn event(&mut self, event: &Event<'_>) {
        match event {
            Event::Label { name } => (*name).clone_into(&mut self.label),
            Event::Unknown { kind, name } => {
                *self
                    .gaps
                    .entry(((*kind).to_owned(), (*name).to_owned()))
                    .or_default()
                    .entry(self.label.clone())
                    .or_default() += 1;
            }
            Event::Tag { name, .. } if *name == "imgblk" => self.block = Some(Vec::new()),
            Event::Tag { name, .. } if *name == "/imgblk" => {
                let held = self.block.take().unwrap_or_default().join(" ");
                *self
                    .blocks
                    .entry(held)
                    .or_default()
                    .entry(self.label.clone())
                    .or_default() += 1;
            }
            Event::Tag { name, .. } => {
                if let Some(block) = &mut self.block {
                    block.push((*name).to_owned());
                }
            }
            _ => {}
        }
    }
}

impl Watch for Tally {
    type Branch = EffectClock;

    fn starts(&mut self, label: &str) {
        label.clone_into(&mut self.label);
        self.waits = 0;
    }

    fn command(
        &mut self,
        clock: &mut EffectClock,
        natives: &Natives<'_>,
        command: &natives::Command,
    ) {
        self.rare_command(command);
        self.shake(command);
        self.ask(command);
        if let natives::Command::Char {
            name,
            place: Some(x),
            ..
        } = command
            && natives.standing.other_at(name, *x).is_some()
        {
            self.event(&Event::Unknown {
                kind: "screen",
                name: "char into a slot another character stands in",
            });
        }
        if let natives::Command::Layer {
            parent: Some(parent),
            id,
            src: None,
            position: Some([x, _]),
            ..
        } = command
            && parent == "chara"
            && natives.standing.x_of(id).is_some()
            && natives::slot_depth(*x).is_none()
        {
            self.event(&Event::Unknown {
                kind: "screen",
                name: "chara layer moves a character to no slot",
            });
        }
        clock.stand_change(command);
        if let Some(start) = clock.track(command) {
            self.track(&start);
        }
        let Some(since) = clock.take(command) else {
            return;
        };
        self.asides += 1;
        if since[0] < BREAK_MS {
            self.closest = Some(self.closest.unwrap_or(u64::MAX).min(since[0]));
        }
        let crowds = since.map(|ms| u64::from(ms < EFFECT_CUT_MS));
        if crowds.contains(&1) {
            let counts = self.crowded.entry(self.label.clone()).or_default();
            counts[0] += crowds[0];
            counts[1] += crowds[1];
        }
    }

    fn wait(&mut self, clock: &mut EffectClock, wait: &Wait) {
        let stands = clock.wait(wait);
        match wait {
            Wait::Key => self.key_wait(stands),
            Wait::Layers | Wait::Layer { .. } => self.rare(0),
            _ => {}
        }
    }
}

pub fn run(data_dir: &Path, out: &Path) -> Result<(), String> {
    let archives = crate::archives::Archives::open(data_dir)?;
    let exec = archives.script()?;
    let labels = named_labels(&exec);

    let Walks {
        labels:
            Walk {
                watch: all,
                cuts: label_cuts,
                ..
            },
        play: Walk {
            watch: play,
            cuts: play_cuts,
            ..
        },
        reached,
    } = install::walk::walks::<Tally>(&exec)?;
    let reached_labels: BTreeSet<&str> = reached.keys().map(String::as_str).collect();

    let mut report = render(
        &labels,
        &all,
        &label_cuts,
        &play,
        &play_cuts,
        &reached_labels,
    );
    report += &render_rare(&all);
    report += &render_blocks(&all);
    let files = crate::script_assets::Files::new(archives.paths());
    report += &render_motion(&exec, &all, &files, &mut |path| archives.read(path).ok());
    let (gallery, errors) =
        engine::extra::Gallery::read(|path| archives.exists(path), |path| archives.read(path));
    if !errors.is_empty() {
        return Err(errors.join(", "));
    }
    report += &render_undrawn(&gallery, &all.asked);
    report += &crate::script_assets::render(
        &files,
        &all.asked,
        &play.asked,
        &reached_labels,
        &mut |path| archives.read(path).ok(),
    );
    std::fs::write(out, report).map_err(|error| format!("{}: {error}", out.display()))?;
    println!(
        "{} named labels, {} reached in play; {} gaps; written to {}",
        labels.len(),
        reached_labels.len(),
        all.gaps.len(),
        out.display()
    );
    Ok(())
}

fn render_undrawn(gallery: &engine::extra::Gallery, asked: &crate::script_assets::Asked) -> String {
    let drawn: BTreeSet<&str> = asked
        .keys()
        .filter(|(kind, _)| matches!(*kind, "cg" | "layer"))
        .map(|(_, src)| src.as_str())
        .collect();
    let undrawn: Vec<&str> = gallery
        .cgs
        .iter()
        .flatten()
        .map(String::as_str)
        .filter(|cg| !drawn.contains(cg))
        .collect();
    format!(
        "\nCG tab: {} rows, {} variants, {} no command draws: {undrawn:?}\n",
        gallery.cgs.len(),
        gallery.cgs.iter().flatten().count(),
        undrawn.len()
    )
}

fn story_kinds(src: &str, text: &str) -> Vec<String> {
    let mut kinds = Vec::new();
    if text.contains("<animate") {
        kinds.push("animate".to_owned());
    }
    for (_, rest) in text
        .match_indices("m:fps=")
        .map(|(at, _)| text.split_at(at + 6))
    {
        let fps: String = rest
            .chars()
            .skip(1)
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        kinds.push(format!("cells@{fps}"));
    }
    if text.contains("{$") || src.contains('?') {
        kinds.push("query".to_owned());
    }
    for (at, _) in text.match_indices("<a:audio") {
        let tag = text[at..].split('>').next().unwrap_or_default();
        let begin = tag
            .split_once("begin=")
            .and_then(|(_, rest)| rest.get(1..))
            .and_then(|rest| rest.split(['\'', '"']).next());
        kinds.push(begin.map_or_else(|| "audio".to_owned(), |begin| format!("audio@{begin}")));
    }
    kinds.dedup();
    kinds
}

type Motion = BTreeMap<String, BTreeSet<String>>;

fn motion_row(
    text: &mut String,
    by_label: &mut Motion,
    order: &BTreeMap<&str, u32>,
    head: &str,
    kinds: &[String],
    labels: &BTreeMap<String, u64>,
) {
    let calls: u64 = labels.values().sum();
    let mut sorted: Vec<&String> = labels.keys().collect();
    sorted.sort_by_key(|label| order.get(label.as_str()).copied().unwrap_or(u32::MAX));
    let soonest: Vec<&str> = sorted.iter().take(5).map(|label| label.as_str()).collect();
    let _ = writeln!(
        text,
        "{head}\t{calls}\t{}\t{}",
        sorted.len(),
        soonest.join(" ")
    );
    for label in sorted {
        by_label
            .entry(label.clone())
            .or_default()
            .extend(kinds.iter().cloned());
    }
}

fn render_motion(
    exec: &Exec,
    all: &Tally,
    files: &crate::script_assets::Files<'_>,
    read: &mut impl FnMut(&str) -> Option<Vec<u8>>,
) -> String {
    let order: BTreeMap<&str, u32> = exec
        .labels
        .iter()
        .map(|label| (label.name.as_str(), label.offset))
        .collect();
    let mut by_label = Motion::new();
    let mut text = String::from("\nshakes as taken: arguments, calls, labels, soonest labels\n");
    for (shake, labels) in &all.shakes {
        let kind = shake
            .split_once(' ')
            .map_or(shake.as_str(), |(kind, _)| kind);
        motion_row(
            &mut text,
            &mut by_label,
            &order,
            shake,
            &[kind.to_owned()],
            labels,
        );
    }
    for ((kind, name), labels) in &all.gaps {
        if kind == "tag" && name.starts_with("shake") {
            let head = format!("{name} (not taken)");
            motion_row(
                &mut text,
                &mut by_label,
                &order,
                &head,
                std::slice::from_ref(name),
                labels,
            );
        }
    }
    text += "\nstory SVGs that move or sound: tag, id, kinds, calls, labels, soonest labels\n";
    for ((kind, src), labels) in &all.asked {
        if !matches!(*kind, "cg" | "layer") {
            continue;
        }
        let Some(svg) = files.story_svg(src, read) else {
            continue;
        };
        let kinds = story_kinds(src, &svg);
        if kinds.is_empty() {
            continue;
        }
        let head = format!(
            "{kind}\t{}\t{}",
            crate::script_assets::id(src),
            kinds.join(",")
        );
        motion_row(&mut text, &mut by_label, &order, &head, &kinds, labels);
    }
    let mut ranked: Vec<(&String, &BTreeSet<String>)> = by_label.iter().collect();
    ranked.sort_by_key(|(label, kinds)| {
        (
            std::cmp::Reverse(kinds.len()),
            order.get(label.as_str()).copied().unwrap_or(u32::MAX),
        )
    });
    text += "\nlabels by those kinds, most first, soonest first\n";
    for (label, kinds) in ranked.iter().take(20) {
        let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
        let _ = writeln!(text, "{label}\t{}\t{}", kinds.len(), kinds.join(","));
    }
    text
}

fn render_blocks(all: &Tally) -> String {
    let mut ranked: Vec<(u64, &String, &BTreeMap<String, u64>)> = all
        .blocks
        .iter()
        .map(|(held, labels)| (labels.values().sum(), held, labels))
        .collect();
    ranked.sort_by_key(|&(calls, held, _)| (std::cmp::Reverse(calls), held));
    let mut text = String::from("\nimgblk contents: calls, labels, first labels, tags held\n");
    for (calls, held, labels) in ranked {
        let first: Vec<&str> = labels.keys().take(3).map(String::as_str).collect();
        let _ = writeln!(
            text,
            "{calls}\t{}\t{}\t{held}",
            labels.len(),
            first.join(",")
        );
    }
    text
}

fn render_rare(all: &Tally) -> String {
    let mut ranked: Vec<(&String, &[u64; RARE.len()])> = all.rare.iter().collect();
    ranked.sort_by_key(|(label, counts)| {
        let kinds = counts.iter().filter(|&&count| count > 0).count();
        let total: u64 = counts.iter().sum();
        (
            std::cmp::Reverse(kinds),
            std::cmp::Reverse(total),
            (*label).clone(),
        )
    });
    let mut text = format!(
        "\nrarer tags before each label walk branch's {EARLY_WAITS}th key wait\nlabel\t{}\n",
        RARE.join("\t")
    );
    for (label, counts) in ranked.iter().take(40) {
        let counts: Vec<String> = counts.iter().map(u64::to_string).collect();
        let _ = writeln!(text, "{label}\t{}", counts.join("\t"));
    }
    text
}

fn render(
    labels: &[&str],
    all: &Tally,
    label_cuts: &Cuts,
    play: &Tally,
    play_cuts: &Cuts,
    reached: &BTreeSet<&str>,
) -> String {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "named labels {}; reached in play {}; label walk cuts: steps {} forks {} errors {:?}; play walk cuts: steps {} forks {} errors {:?}\nlabel walk ends {:?}\nplay walk ends {:?}",
        labels.len(),
        reached.len(),
        label_cuts.steps,
        label_cuts.forks,
        label_cuts.errors,
        play_cuts.steps,
        play_cuts.forks,
        play_cuts.errors,
        label_cuts.ends,
        play_cuts.ends
    );
    let unreached: Vec<&str> = labels
        .iter()
        .copied()
        .filter(|label| !reached.contains(label))
        .collect();
    let _ = writeln!(text, "labels not reached in play: {}", unreached.join(","));
    let _ = writeln!(
        text,
        "kind\tname\tcalls(all starts)\tlabels\tlabels reached in play\tcalls(play walk)\tfirst labels"
    );
    for (gap, by_label) in &all.gaps {
        let calls: u64 = by_label.values().sum();
        let in_play = by_label
            .keys()
            .filter(|label| reached.contains(label.as_str()))
            .count();
        let play_calls: u64 = play.gaps.get(gap).map_or(0, |labels| labels.values().sum());
        let first: Vec<&str> = by_label.keys().take(4).map(String::as_str).collect();
        let _ = writeln!(
            text,
            "{}\t{}\t{calls}\t{}\t{in_play}\t{play_calls}\t{}",
            gap.0,
            gap.1,
            by_label.len(),
            first.join(",")
        );
    }
    for (walk, tally) in [("all starts", all), ("play walk", play)] {
        let loose: u64 = tally.crowded.values().map(|counts| counts[0]).sum();
        let strict: u64 = tally.crowded.values().map(|counts| counts[1]).sum();
        let labels: Vec<&str> = tally.crowded.keys().map(String::as_str).collect();
        let _ = writeln!(
            text,
            "effects set aside ({walk}): {}, closest two {:?} ms apart (loose); inside a set-aside effect's 300 ms: loose {loose}, strict {strict}, labels {}: {}",
            tally.asides,
            tally.closest,
            labels.len(),
            labels.join(",")
        );
    }
    for (walk, tally) in [("all starts", all), ("play walk", play)] {
        let over: Vec<String> = tally
            .tracks
            .iter()
            .filter(|(_, counts)| counts[0] > 0)
            .map(|(label, counts)| format!("{label} {}", counts[0]))
            .collect();
        let sum = |at: usize| -> u64 { tally.tracks.values().map(|counts| counts[at]).sum() };
        let _ = writeln!(
            text,
            "track starts ({walk}): over a steady track {} in {} labels, over a fading one {}, inside a set-aside track's 300 ms {}, a restart of the playing track {}; steady by label: {}",
            sum(0),
            over.len(),
            sum(1),
            sum(2),
            sum(3),
            over.join(",")
        );
    }
    for (name, by_label) in &all.save_waits {
        let firsts: Vec<String> = by_label
            .iter()
            .filter(|(label, _)| !label.contains("_h"))
            .take(12)
            .map(|(label, waits)| format!("{label}@{waits}"))
            .collect();
        let _ = writeln!(
            text,
            "{name}: the first such key wait, counted from the label's start (first 12 labels, no h label): {}",
            firsts.join(",")
        );
    }
    for (gap, by_label) in &play.gaps {
        if !all.gaps.contains_key(gap) {
            let calls: u64 = by_label.values().sum();
            let _ = writeln!(
                text,
                "{}\t{}\t0\t0\t{}\t{calls}\tplay walk only",
                gap.0,
                gap.1,
                by_label.len()
            );
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use natives::{Command, Wait};

    use super::{BREAK_MS, EffectClock, TrackStart, story_kinds};

    fn effect(cut_ms: u32) -> Command {
        Command::Se {
            src: "s".to_owned(),
            volume: 1.0,
            looping: false,
            cut_ms,
            rise_ms: 0,
        }
    }

    fn track(src: Option<&str>, fade: f32) -> Command {
        Command::Sound {
            src: src.map(str::to_owned),
            volume: None,
            fade,
        }
    }

    #[test]
    fn a_story_audio_is_listed_with_its_begin() {
        let svg = "<a:audio xlink:href='./s.wav' begin='0.02'/><a:audio xlink:href='./t.wav'/>";
        assert_eq!(story_kinds("a", svg), ["audio@0.02", "audio"]);
    }

    #[test]
    fn a_key_wait_inside_a_char_crossfade_is_told_from_one_after_it() {
        let char_change = Command::Char {
            name: "a".to_owned(),
            dress: None,
            expression: "b".to_owned(),
            place: None,
            ms: 500,
        };
        let mut clock = EffectClock::default();
        clock.stand_change(&char_change);
        clock.wait(&Wait::Time(300));
        assert!(clock.wait(&Wait::Key)[0], "200 ms of the crossfade left");
        assert!(!clock.wait(&Wait::Key)[0], "the reader's wait ended it");
        clock.stand_change(&char_change);
        clock.wait(&Wait::Transition);
        assert!(!clock.wait(&Wait::Key)[0], "an untimed wait ends it");
    }

    #[test]
    fn a_key_wait_under_a_filter_or_a_sestop_fade_is_told_from_one_after_them() {
        let filter = |text: &str| Command::Filter {
            character: true,
            text: text.to_owned(),
        };
        let mut clock = EffectClock::default();
        clock.stand_change(&filter("mono"));
        clock.stand_change(&Command::SeStop { ms: 1_000 });
        clock.wait(&Wait::Time(600));
        assert_eq!(
            clock.wait(&Wait::Key)[..3],
            [false, true, true],
            "both stand"
        );
        clock.stand_change(&filter(""));
        assert_eq!(
            clock.wait(&Wait::Key)[..5],
            [false; 5],
            "the filter cleared, the reader's wait ended the fade"
        );
    }

    #[test]
    fn a_key_wait_with_no_music_and_no_loop_is_told_from_one_with_either() {
        let mut clock = EffectClock::default();
        assert!(clock.wait(&Wait::Key)[5], "nothing plays");
        clock.stand_change(&Command::Se {
            src: "loop".to_owned(),
            volume: 1.0,
            looping: true,
            cut_ms: 0,
            rise_ms: 0,
        });
        assert!(!clock.wait(&Wait::Key)[5], "a loop plays");
        clock.stand_change(&Command::SeStop { ms: 0 });
        clock.stand_change(&Command::Sound {
            src: Some("track".to_owned()),
            volume: None,
            fade: 0.0,
        });
        assert!(!clock.wait(&Wait::Key)[5], "a track plays");
    }

    #[test]
    fn a_key_wait_with_music_a_loop_and_a_voice_is_told_until_the_voice_page_ends() {
        let mut clock = EffectClock::default();
        clock.stand_change(&Command::Sound {
            src: Some("track".to_owned()),
            volume: None,
            fade: 0.0,
        });
        clock.stand_change(&Command::Se {
            src: "loop".to_owned(),
            volume: 1.0,
            looping: true,
            cut_ms: 0,
            rise_ms: 0,
        });
        clock.stand_change(&Command::Voice {
            name: "line".to_owned(),
        });
        assert!(clock.wait(&Wait::Key)[3], "music, loop and voice");
        assert!(!clock.wait(&Wait::Key)[3], "the next page has no voice");
        clock.stand_change(&Command::Voice {
            name: "line".to_owned(),
        });
        clock.stand_change(&Command::SeStop { ms: 0 });
        assert!(!clock.wait(&Wait::Key)[3], "the loop stopped");
    }

    #[test]
    fn a_track_start_over_a_steady_one_is_told_from_one_over_a_fading_one() {
        let mut clock = EffectClock::default();
        assert_eq!(
            clock.track(&track(Some("01"), 1.0)),
            None,
            "nothing plays yet"
        );
        assert_eq!(
            clock.track(&track(Some("02"), 0.0)),
            Some(TrackStart::OverFading { third: false }),
            "the first still fades in"
        );
        clock.wait(&Wait::Time(100));
        assert_eq!(
            clock.track(&track(Some("03"), 0.0)),
            Some(TrackStart::OverSteady)
        );
        clock.wait(&Wait::Time(100));
        assert_eq!(
            clock.track(&track(Some("04"), 0.0)),
            Some(TrackStart::OverFading { third: true }),
            "inside the set-aside track's 300 ms"
        );
        clock.wait(&Wait::Time(300));
        assert_eq!(
            clock.track(&track(Some("04"), 0.0)),
            Some(TrackStart::Restart),
            "the playing track's own source"
        );
        clock.wait(&Wait::Time(300));
        assert_eq!(clock.track(&track(None, 0.5)), None, "a volume change");
        assert_eq!(
            clock.track(&track(Some("05"), 0.0)),
            Some(TrackStart::OverFading { third: false })
        );
        assert_eq!(clock.track(&Command::MusicStop { fade: 1.0 }), None);
        assert_eq!(
            clock.track(&track(Some("06"), 0.0)),
            None,
            "the stop left nothing playing"
        );
    }

    #[test]
    fn an_effect_over_a_sounding_one_reports_the_time_since_the_last_set_aside() {
        let mut clock = EffectClock::default();
        assert_eq!(clock.take(&effect(300)), None, "nothing sounds yet");
        assert_eq!(clock.take(&effect(300)), Some([BREAK_MS; 2]));
        clock.wait(&Wait::Time(100));
        clock.wait(&Wait::Transition);
        assert_eq!(clock.take(&effect(300)), Some([100, 100 + BREAK_MS]));
        assert_eq!(clock.take(&effect(0)), None, "<se> sets nothing aside");
        assert_eq!(clock.take(&Command::SeStop { ms: 0 }), None);
        assert_eq!(
            clock.take(&effect(300)),
            None,
            "the stop left nothing sounding"
        );
    }
}
