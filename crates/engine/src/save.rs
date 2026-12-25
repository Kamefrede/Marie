//! Saving and loading the engine: one place, so the save follows the engine's wait state as it changes.

use std::collections::{HashMap, VecDeque};

use format::exec::Exec;
use natives::{Command, Wait};
use saves::Save;
use saves::slot::{self, Head, Slot, Store};

use scene::Micros;

use crate::{Audio, Engine, GLOBAL, Mode, Pictures, ReaderWait, frame_time};

/// The PC's load restarts the music through `0x6268f0(0x3e8)` and a looping effect through `0x626c90(0x3e8)`: each
/// rises from silence over 1,000 ms, and the play call (`0x6277d0`) fades what the channel played over 300 ms.
const LOAD_RISE_MS: u32 = 1000;
const EFFECT_CUT_MS: u32 = 300;
/// The PC's pre-load fades the `<se>` channel out over 1,000 ms (`0x626d80`): a looping effect playing at the load
/// fades that long under the saved one's rise (leftovers-32 r1: -360 to silence in about 1,000 ms from `loadgame`).
const LOAD_EFFECT_OUT_MS: u32 = 1000;
/// The PC's pre-load fades the music over 300 ms (`0x627130` -> `0x6269d0(0x12c)`) and the voice over 500 ms
/// (`0x64e5c0` -> `0x627850(9, 0x1f4)`); the voice is not played again.
const LOAD_MUSIC_OUT_S: f32 = 0.3;
const LOAD_VOICE_OUT_MS: u32 = 500;
/// The saved music and looping effect rise from this long after the load, once the old track's fade has ended. The PC
/// restarts them when the script resumes after the message window's 300 ms hide (`tween_build` 300, sine, ending 247
/// ms after `loadgame`), then opens and decodes the track (176 ms, the host's load): leftovers-32 r1 starts them 441
/// ms after `loadgame`, the old track silent from 290 ms. Ours keeps the rule and drops the host's decode.
pub const LOAD_START_MS: u32 = 300;
/// The screen stays black from the load until [`LOAD_START_MS`], then fades in from black over 500 ms, linear: the PC
/// draws only its clear and black from `end fade out` to `begin fade in 500`, then the restored scene under the
/// black (leftovers-32 r1, 45,683 to 46,799 ms). Its black also holds through the host's slot read, decode and picture
/// loads (about 440 ms); ours keeps the rule and drops those.
pub const LOAD_FADE_IN: Micros = 500_000;
/// The latest the black holds past the load for the restored pictures' exact copies, where a platform draws a
/// picture's first copy before its exact one ([`crate::Pictures::exact_pending`]): the PC's own fade in began 739 ms
/// after `loadgame` (leftovers-33), its black held through the host's picture loads. The saved sounds keep
/// [`LOAD_START_MS`].
pub const LOAD_EXACT_MS: u32 = 739;

/// Keeps `standing` to the commands that rebuild the screen, the music and the text block's place once `command` is
/// applied: a `<cg>` starts the pictures afresh, the clears drop what they clear, the music keeps one `<sound>` with
/// its last file, and the place its last message 173. A character keeps one `<char>` with its last expression and the dress and place
/// it last set, so a load asks for its current picture alone, not every expression since the last clear. The window
/// keeps one `<msgframe>` folding every frame name and visibility so far, `_ms_out` showing it, and its last `<message color>`. Each filter keeps its last setting. The camera keeps the `<layercamera>`s that set its last targets and their start points, with their times, until a `<cg>` resets it. A `<shake>`
/// or a `<sestop>` fade still running at the save is not kept: a load starts from a still screen, and no sound effect
/// is restored to fade. A looping effect stands until the next effect or `<sestop>`; the load plays it again rising
/// over [`LOAD_RISE_MS`], as the PC's load restarts the `<se>` channel's looping effect by number (`0x627070`).
pub fn stand(standing: &mut Vec<(Command, Micros)>, command: &Command, time: Micros) {
    let snapped = match command {
        Command::Cg { src, .. } | Command::Movie { src } => {
            let camera_reset = matches!(command, Command::Cg { .. });
            standing.retain(|(kept, _)| match kept {
                // The engine keeps the story layers over a new picture: only the characters leave with it.
                Command::Cg { .. } | Command::Char { .. } => false,
                Command::Camera { .. } => !camera_reset,
                _ => true,
            });
            Command::Cg {
                src: src.clone(),
                mask: None,
                ms: 0,
                hide: false,
                shade: false,
            }
        }
        Command::LayerClear {
            parent: cleared_parent,
            id: cleared,
            ..
        } => {
            standing.retain(|(kept, _)| {
                !matches!(kept, Command::Layer { parent, id, .. }
                    if parent == cleared_parent && cleared.as_ref().is_none_or(|cleared| cleared == id))
            });
            return;
        }
        Command::CharClear { name: cleared, .. } => {
            standing.retain(|(kept, _)| {
                let Command::Char { name, .. } = kept else {
                    return true;
                };
                cleared.as_ref().is_some_and(|cleared| cleared != name)
            });
            return;
        }
        Command::Char {
            name,
            dress,
            expression,
            place,
            ..
        } => {
            fold_char(standing, name, dress.as_deref(), expression, *place, time);
            return;
        }
        Command::Layer { .. } | Command::SlotLeave { .. } => match fold_layer(standing, command) {
            Some(layer) => layer,
            None => return,
        },
        Command::Camera { .. } => {
            keep_camera(standing, command, time);
            return;
        }
        Command::Sound { src, .. } => fold_sound(standing, src.as_ref()),
        Command::Se { .. } | Command::SeStop { .. } => match fold_effect(standing, command) {
            Some(effect) => effect,
            None => return,
        },
        Command::MusicStop { .. } => {
            standing.retain(|(kept, _)| !matches!(kept, Command::Sound { .. }));
            return;
        }
        Command::MessageAlign { .. }
        | Command::MessageColor { .. }
        | Command::TextSpeed { .. }
        | Command::FontSize { .. } => {
            let kind = std::mem::discriminant(command);
            standing.retain(|(kept, _)| std::mem::discriminant(kept) != kind);
            command.clone()
        }
        Command::MessageFrame { src, visible } => fold_frames(standing, src.clone(), *visible),
        // `_ms_out` sets the window's shown flag again (`0x650bbd` -> `0x65fed0(1)`), a field the PC's save holds.
        Command::MessageOut => fold_frames(standing, None, Some(true)),
        Command::Filter { character, .. } => {
            standing.retain(|(kept, _)| !matches!(kept, Command::Filter { character: other, .. } if other == character));
            command.clone()
        }
        Command::Message(_)
        | Command::MessageClear
        | Command::Speaker { .. }
        | Command::Label { .. }
        | Command::Voice { .. }
        | Command::Shake { .. }
        | Command::ShakeStop
        | Command::Scene { .. }
        | Command::Effect { .. }
        | Command::ImageBlock(_) => return,
    };
    standing.push((snapped, time));
}

/// One `<msgframe>` from `standing`'s and the new `src` and `visible`, the new ones first; the old ones leave `standing`.
fn fold_frames(
    standing: &mut Vec<(Command, Micros)>,
    src: Option<String>,
    visible: Option<bool>,
) -> Command {
    let mut folded = (src, visible);
    standing.retain(|(kept, _)| {
        let Command::MessageFrame { src, visible } = kept else {
            return true;
        };
        folded = (
            folded.0.take().or_else(|| src.clone()),
            folded.1.or(*visible),
        );
        false
    });
    let (src, visible) = folded;
    Command::MessageFrame { src, visible }
}

/// Returns the `<layer>` to stand with no time, or folds a character's move into its standing `<char>`: a
/// `<layer parent='chara'>` naming a standing character places it at the layer's x, and message 162's leave drops the
/// other character standing at its x, as the engine applies both. A load places the character there at once.
fn fold_layer(standing: &mut Vec<(Command, Micros)>, command: &Command) -> Option<Command> {
    match command {
        Command::SlotLeave { name, x } => {
            // A character's last `<char>` holds where it stands; its dressless one may hold an earlier place.
            let mut last = HashMap::new();
            for (kept, _) in standing.iter() {
                if let Command::Char { name, place, .. } = kept {
                    last.insert(name.clone(), place.unwrap_or(crate::SCREEN_CENTRE));
                }
            }
            standing.retain(|(kept, _)| {
                !matches!(kept, Command::Char { name: other, .. }
                    if other != name && last.get(other).is_some_and(|place| (place - x).abs() < 0.5))
            });
            None
        }
        Command::Layer {
            parent,
            id,
            src: None,
            position,
            ..
        } if parent.as_deref() == Some("chara")
            && standing
                .iter()
                .any(|(kept, _)| matches!(kept, Command::Char { name, .. } if name == id)) =>
        {
            for (kept, _) in standing.iter_mut() {
                if let (Command::Char { name, place, .. }, Some([x, _])) = (kept, position)
                    && name == id
                {
                    *place = Some(*x);
                }
            }
            None
        }
        _ => {
            let mut snapped = command.clone();
            if let Command::Layer {
                src: Some(_), ms, ..
            } = &mut snapped
            {
                *ms = 0;
            }
            Some(snapped)
        }
    }
}

/// The `<se>` channel over a load: what plays fades over the pre-load's [`LOAD_EFFECT_OUT_MS`], under a restarted
/// looping effect's rise. The slot's stop at once (`0x626d50` with 0 calls `0x627850(1, 0)`) finds the channel's handle
/// already cleared by the pre-load's `0x627850(1, 1000)`, so it cuts nothing. A restarted effect starts
/// [`LOAD_START_MS`] into that fade and sets the fading one aside for the rest of it.
fn load_effect(scene: &mut [(Command, Micros)]) -> Audio {
    for (kept, _) in scene {
        if let Command::Se { cut_ms, .. } = kept {
            *cut_ms = LOAD_EFFECT_OUT_MS - LOAD_START_MS;
        }
    }
    Audio::SeStop {
        ms: LOAD_EFFECT_OUT_MS,
    }
}

/// Drops the standing effect and returns `command` to stand in its place when it is a looping effect, as the load
/// plays it.
fn fold_effect(standing: &mut Vec<(Command, Micros)>, command: &Command) -> Option<Command> {
    standing.retain(|(kept, _)| !matches!(kept, Command::Se { .. }));
    let Command::Se {
        src,
        volume,
        looping: true,
        ..
    } = command
    else {
        return None;
    };
    Some(Command::Se {
        src: src.clone(),
        volume: *volume,
        looping: true,
        cut_ms: EFFECT_CUT_MS,
        rise_ms: LOAD_RISE_MS,
    })
}

/// Drops the standing `<sound>` and returns one with track `src`, or, when that is unset, the dropped one's. No play
/// volume: the PC's load plays the track at 100 whatever the save holds (`0x6268f0` hands `0x6277d0` a constant 1.0).
fn fold_sound(standing: &mut Vec<(Command, Micros)>, src: Option<&String>) -> Command {
    let mut src = src.cloned();
    standing.retain(|(kept, _)| {
        let Command::Sound { src: kept_src, .. } = kept else {
            return true;
        };
        src = src.take().or_else(|| kept_src.clone());
        false
    });
    Command::Sound {
        src,
        volume: None,
        fade: 0.0,
    }
}

/// Adds `<layercamera>` `command` started at `time` and drops each standing one whose every target two later ones set
/// again. A load replays the rest each from its own start: the last setter of a target runs on from where it stood,
/// and the one before it gives that tween's start point, as `Camera::set` runs a tween from its last target.
fn keep_camera(standing: &mut Vec<(Command, Micros)>, command: &Command, time: Micros) {
    standing.push((command.clone(), time));
    let mut later = [0_u8; 3];
    let mut keep = vec![true; standing.len()];
    for (index, (kept, _)) in standing.iter().enumerate().rev() {
        let Command::Camera {
            position,
            zoom,
            rotate,
            ..
        } = kept
        else {
            continue;
        };
        let sets = [position.is_some(), zoom.is_some(), rotate.is_some()];
        keep[index] = sets
            .iter()
            .zip(&later)
            .any(|(&set, &count)| set && count < 2);
        for (count, set) in later.iter_mut().zip(sets) {
            *count = count.saturating_add(u8::from(set));
        }
    }
    let mut kept = keep.into_iter();
    standing.retain(|_| kept.next().unwrap_or(true));
}

/// Drops character `name`'s standing `<char>` and returns one showing `expression`, wearing `dress` and standing at
/// `place`, or, where those are unset, the dress and place the dropped one set.
fn fold_char(
    standing: &mut Vec<(Command, Micros)>,
    name: &str,
    dress: Option<&str>,
    expression: &str,
    place: Option<f32>,
    time: Micros,
) {
    let named =
        |kept: &Command| matches!(kept, Command::Char { name: kept_name, .. } if kept_name == name);
    let mut dress = dress.map(str::to_owned);
    let mut place = place;
    for (kept, _) in standing.iter().rev() {
        if let Command::Char {
            name: kept_name,
            dress: kept_dress,
            place: kept_place,
            ..
        } = kept
            && kept_name == name
        {
            dress = dress.or_else(|| kept_dress.clone());
            place = place.or(*kept_place);
        }
    }
    let dressless =
        |kept: &Command| matches!(kept, Command::Char { dress: None, .. }) && named(kept);
    let folded = Command::Char {
        name: name.to_owned(),
        dress: dress.clone(),
        expression: expression.to_owned(),
        place,
        ms: 0,
    };
    // A `<char>` that finds no picture changes the character where it stands in the engine's list.
    if dress.is_none()
        && let Some(at) = standing.iter().position(|(kept, _)| named(kept))
    {
        standing[at] = (folded, time);
        return;
    }
    // A character whose first `<char>` found no picture keeps the screen's centre for every later picture (pages-16,
    // PC quick save and load at `ma_11_11_h`): its dressless `<char>` stays, so a load makes the layer the same way.
    standing.retain(|(kept, _)| !named(kept) || dressless(kept));
    standing.push((folded, time));
}

/// Names a script by where its labels stand and how much memory, code and text it holds: what a save's addresses and
/// message indices point into. The code itself is left out, 3 MB the Vita would hash at each save.
pub fn script_id(exec: &Exec) -> u64 {
    let sizes = [
        exec.memory_size as usize,
        exec.code.len(),
        exec.data.len(),
        exec.message_index.len(),
        exec.messages.len(),
    ];
    let mut bytes: Vec<u8> = sizes
        .iter()
        .flat_map(|&size| (size as u64).to_le_bytes())
        .collect();
    for label in &exec.labels {
        bytes.extend_from_slice(label.name.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&label.offset.to_le_bytes());
    }
    trace::fnv1a64(&bytes)
}

impl Engine<'_> {
    /// Saves to `slot` of `store` with `comment`, the head's thumbnail the platform's capture of the story's frame
    /// and its label the script label the script stands in.
    ///
    /// # Errors
    /// When the engine cannot save here, the platform cannot capture, or the store cannot write; the slot's old file
    /// then stands.
    pub fn save_slot(
        &self,
        store: &mut impl Store,
        slot: Slot,
        comment: String,
    ) -> Result<(), String> {
        self.store_save(store, slot, comment, &self.save()?)
    }

    /// Writes `save` to `slot` of `store` with `comment`, as [`Engine::save_slot`] does with the engine as it stands.
    pub(crate) fn store_save(
        &self,
        store: &mut impl Store,
        slot: Slot,
        comment: String,
        save: &Save,
    ) -> Result<(), String> {
        let place = self.label_at(self.story_ip(save.vm.call_ips()));
        let label = self
            .exec
            .labels
            .iter()
            .position(|label| place.is_some_and(|place| std::ptr::eq(place, label)))
            .map_or(0, |index| u32::try_from(index).unwrap_or(u32::MAX));
        let head = Head {
            comment,
            label,
            thumbnail: store.thumbnail()?,
        };
        slot::store(store, slot, &head, save)
    }

    /// Continues from `slot` of `store` as [`Engine::load`] does.
    ///
    /// # Errors
    /// When the slot's file is missing, unreadable, newer, or of another script.
    pub fn load_slot(
        &mut self,
        store: &impl Store,
        slot: Slot,
        pictures: &mut impl Pictures,
    ) -> Result<(), String> {
        let (_, save) = slot::load(store, slot)?;
        self.load(save, pictures)
    }

    /// The engine as a save, at a key wait or an open choice once the page's segment shows whole: where the PC's save
    /// menu can open, every command the script issued is applied, no transition runs and no text reveals. Of the
    /// reveal only what shows and the segment's end are kept: the page's records, click pauses and screens follow from
    /// its messages.
    ///
    /// # Errors
    /// Anywhere else.
    pub fn save(&self) -> Result<Save, String> {
        // A stop not settled yet is one whose commands are not all applied, or whose `<msgframe visibility=false>`
        // fade still holds the script.
        if self.stopped.is_some() || (self.rest != Some(Wait::Key) && self.choice().is_none()) {
            return Err(format!(
                "frame {}: a save is taken at a key wait or a choice",
                self.frame
            ));
        }
        if self.reveal_end() > frame_time(self.frame.saturating_sub(1)) {
            return Err(format!(
                "frame {}: the page's text still reveals",
                self.frame
            ));
        }
        if self.screens.unsplit {
            return Err(format!(
                "frame {}: a skip passes the page unseen",
                self.frame
            ));
        }
        Ok(Save {
            script: script_id(self.exec),
            frame: self.frame,
            vm: self.vm.state(),
            natives: self.natives.state(),
            page: self.page.clone(),
            reveal: [self.reveal_to, self.segment_to]
                .map(|records| u32::try_from(records).unwrap_or(u32::MAX)),
            speaker: self.speaker.clone(),
            log: self.run.backlog.entries().cloned().collect(),
            voices: self.run.backlog.page_voices().to_vec(),
            voice: self.voice_slot.clone(),
            scene: self.standing_on_the_frame_clock(),
        })
    }

    /// Keeps `command`, applied at `time`, for a save: a `<layercamera>` with its start on the camera's clock.
    pub(crate) fn keep_standing(&mut self, command: &Command, time: Micros) {
        let started = match command {
            Command::Camera { .. } => time + self.camera.ahead,
            _ => time,
        };
        self.replace_passed(command);
        stand(&mut self.standing, command, started);
    }

    /// The end of the jump to the next choice restores the sound as a load does (`0x64f570` -> `0x627070`): the
    /// standing track and looping effect start again, each rising from silence over [`LOAD_RISE_MS`].
    pub(crate) fn restart_standing_sounds(&mut self, sink: &mut impl crate::Sink) {
        let sounds: Vec<Audio> = self
            .standing
            .iter()
            .filter_map(|(kept, _)| match kept.clone() {
                Command::Sound { src: Some(src), .. } => Some(Audio::Music {
                    src: Some(src),
                    volume: Some(1.0),
                    fade: 0.0,
                    rise_ms: LOAD_RISE_MS,
                    looping: true,
                }),
                Command::Se {
                    src,
                    volume,
                    looping,
                    cut_ms,
                    rise_ms,
                } => Some(Audio::Se {
                    src,
                    volume,
                    looping,
                    cut_ms,
                    rise_ms,
                }),
                _ => None,
            })
            .collect();
        for sound in sounds {
            self.play(sound, sink);
        }
    }

    /// The standing commands, each `<layercamera>`'s start moved from the camera's clock to the frame clock, so a load,
    /// whose camera starts with no lead, runs its tween on from where it stood.
    fn standing_on_the_frame_clock(&self) -> Vec<(Command, Micros)> {
        let mut standing = self.standing.clone();
        for (command, start) in &mut standing {
            if matches!(command, Command::Camera { .. }) {
                *start = start.saturating_sub(self.camera.ahead);
            }
        }
        standing
    }

    /// Continues from `save` as a fresh engine would, in [`Engine::mode`] as set: the script where it was, the
    /// screen and music rebuilt by name over the next steps without trace events or lateness, the page's screen whole
    /// (as after a click at its start) with its records and click pauses counted again, and the lookahead run again
    /// so the platform prepares the page's next messages. Compare mode resumes on the next step, as the unbroken run
    /// does a frame after the segment shows whole. Global (class 3) variables keep their current values, as the PC's
    /// slot load skips them (`malie_fabula.exe` `0x638610` -> `0x6278b0` -> `0x681910` -> `0x6829b0` with 0).
    /// Nothing else outlives the game left: only [`Engine::run`], [`Engine::pad`], the natives' unused picks and the screens' own memory carry over, and the
    /// backlog takes the save's log, as the PC's save holds its log (backlog-11).
    ///
    /// # Errors
    /// When the save was made with another script; the engine then runs on as before the load.
    pub fn load(&mut self, mut save: Save, pictures: &mut impl Pictures) -> Result<(), String> {
        if save.script != script_id(self.exec) {
            return Err("the save was made with another script".to_owned());
        }
        let logged = save.log.iter().flat_map(|entry| &entry.messages);
        if let Some(index) = logged
            .copied()
            .find(|&index| self.exec.message_utf16(index).is_none())
        {
            return Err(format!(
                "the save's log holds message {index}, not in the script"
            ));
        }
        let memory = self.vm.state().memory;
        let globals = self
            .exec
            .variables
            .iter()
            .filter(|variable| variable.class == GLOBAL);
        for global in globals {
            let at = global.address as usize..(global.address + global.size) as usize;
            let kept = memory.get(at.clone());
            let saved = save.vm.memory.get_mut(at);
            if let (Some(kept), Some(saved)) = (kept, saved) {
                saved.copy_from_slice(kept);
            }
        }
        let mut fresh = Engine::new(self.exec, Vec::new(), self.scene.white)?;
        fresh
            .vm
            .restore(&save.vm)
            .map_err(|error| error.to_string())?;
        fresh.run = std::mem::take(&mut self.run);
        fresh.run.backlog.restore(save.log, save.voices);
        fresh.voice_slot = save.voice;
        fresh.run_changes = fresh.run.changes.count();
        fresh.natives = self.natives.fresh();
        fresh.pad = self.pad;
        fresh.file_page = self.file_page;
        fresh.backlog_opening = self.backlog_opening;
        // A button held through the load lifts with no click: the PC turned no page after a left button released 2.5 s
        // past its load (leftovers-29 r2).
        if matches!(self.pointer_rest, crate::PointerRest::Down) {
            fresh.touch_down = Some(crate::Touch::Held);
        }
        *self = fresh;
        self.natives.restore(save.natives);
        let at_choice = self.choice().is_some();
        self.frame = save.frame;
        let from_now = |ms: u32| frame_time(self.frame) + Micros::from(ms) * 1000;
        self.load_black = Some((from_now(LOAD_START_MS), from_now(LOAD_EXACT_MS)));
        self.reader_wait = if self.run.mode == Mode::Play && !at_choice {
            ReaderWait::Advance
        } else {
            ReaderWait::None
        };
        self.rest = Some(if at_choice {
            Wait::Unanswered
        } else {
            Wait::Key
        });
        for &index in &save.page {
            self.add_records(index);
        }
        self.page = save.page;
        // The page shows whole once the window has faded in, not segment by segment.
        self.reveal_from = 0;
        [self.reveal_to, self.segment_to] = save.reveal.map(|records| records as usize);
        self.shown_as = self.segment_state();
        self.reveal_pauses = self
            .page_pauses
            .iter()
            .filter(|&&pause| pause <= self.segment_to)
            .count();
        self.reveal_start = frame_time(self.frame);
        self.reveal_cut = Some(self.reveal_start);
        self.speaker = save.speaker;
        let mut scene = save.scene;
        self.load_sounds(&mut scene);
        self.restoring = scene.len();
        let (held, starts): (VecDeque<_>, VecDeque<_>) = scene.into_iter().unzip();
        self.held = held;
        self.passing = crate::skip_pass::Passing::default();
        self.restore_starts = starts;
        if self.restoring == 0 {
            self.show_restored(frame_time(self.frame));
        }
        self.look_ahead_now(pictures);
        Ok(())
    }

    /// Sends the pre-load's fades and holds the saved music's and looping effect's rises until [`LOAD_START_MS`],
    /// taking the music out of `scene`.
    fn load_sounds(&mut self, scene: &mut Vec<(Command, Micros)>) {
        self.audio.extend([
            Audio::MusicStop {
                fade: LOAD_MUSIC_OUT_S,
            },
            Audio::VoiceStop {
                ms: LOAD_VOICE_OUT_MS,
            },
            load_effect(scene),
        ]);
        let now = frame_time(self.frame);
        let mut rises = Vec::new();
        // The PC's load restarts the saved track at play volume 100, rising from silence (`0x627070`).
        scene.retain(|(kept, _)| {
            let Command::Sound { src, .. } = kept else {
                return true;
            };
            stand(&mut self.standing, kept, now);
            if let Some(src) = src {
                rises.push(Audio::Music {
                    src: Some(src.clone()),
                    volume: Some(1.0),
                    fade: 0.0,
                    rise_ms: LOAD_RISE_MS,
                    looping: true,
                });
            }
            false
        });
        self.load_rises = Some((now + Micros::from(LOAD_START_MS) * 1000, rises));
    }
}

#[cfg(test)]
mod tests {
    use natives::Command;

    use super::stand;

    fn chara(name: &str) -> Command {
        Command::Char {
            name: name.to_owned(),
            dress: Some("d".to_owned()),
            expression: "e".to_owned(),
            place: Some(400.0),
            ms: 350,
        }
    }

    fn names(standing: &[(Command, u64)]) -> Vec<&str> {
        standing
            .iter()
            .filter_map(|(command, _)| match command {
                Command::Char { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect()
    }

    /// A `<cg>` takes the characters off but leaves the story layers standing, as the engine draws them on over the
    /// new picture, so a load after it shows the layers too (engine-sweep: 11 labels' loads lost a layer).
    #[test]
    fn a_cg_keeps_the_story_layers_for_a_load() {
        let layer = Command::Layer {
            parent: None,
            id: "l".to_owned(),
            src: Some(natives::LayerSource::Picture("p".to_owned())),
            position: None,
            center: None,
            scale: None,
            rotate: None,
            opacity: Some(0.8),
            ms: 500,
            accel: 0,
            mask: None,
        };
        let mut standing = Vec::new();
        for command in [chara("a"), layer] {
            stand(&mut standing, &command, 0);
        }
        stand(
            &mut standing,
            &Command::Cg {
                src: "c".to_owned(),
                mask: None,
                ms: 1000,
                hide: true,
                shade: false,
            },
            0,
        );
        assert_eq!(names(&standing), Vec::<&str>::new());
        let layers: Vec<_> = standing
            .iter()
            .filter_map(|(command, _)| match command {
                Command::Layer { id, ms, .. } => Some((id.as_str(), *ms)),
                _ => None,
            })
            .collect();
        assert_eq!(layers, [("l", 0)]);
    }

    /// Message 162's leave goes by where a character stands now: it takes both `<char>`s of one made without a picture,
    /// or neither, and one never placed stands at the screen's centre, 512, as in the engine.
    #[test]
    fn a_slot_leave_goes_by_the_characters_last_place() {
        let char = |name: &str, dress: Option<&str>, place| Command::Char {
            name: name.to_owned(),
            dress: dress.map(str::to_owned),
            expression: "e".to_owned(),
            place,
            ms: 0,
        };
        let left = |x| {
            let mut standing = Vec::new();
            for command in [
                char("a", None, Some(400.0)),
                char("a", Some("d"), Some(200.0)),
                char("b", Some("d"), None),
                Command::SlotLeave {
                    name: "c".to_owned(),
                    x,
                },
            ] {
                stand(&mut standing, &command, 0);
            }
            names(&standing).join(" ")
        };
        assert_eq!(left(400.0), "a a b");
        assert_eq!(left(200.0), "b");
        assert_eq!(left(512.0), "a a");
    }

    /// `<charclear na='a'>` takes character a off and keeps the others for a load; a bare `<charclear>` takes all.
    #[test]
    fn a_named_charclear_drops_only_that_characters_char() {
        let mut standing = Vec::new();
        for command in [chara("a"), chara("b")] {
            stand(&mut standing, &command, 0);
        }
        let named = Command::CharClear {
            name: Some("a".to_owned()),
            ms: 500,
        };
        stand(&mut standing, &named, 0);
        assert_eq!(names(&standing), ["b"]);
        stand(
            &mut standing,
            &Command::CharClear {
                name: None,
                ms: 500,
            },
            0,
        );
        assert_eq!(names(&standing), Vec::<&str>::new());
    }

    /// Message 162 for a load: the character standing in the slot goes, and the one that slid there keeps its `<char>`
    /// at the slot's x, with no `<layer>` left to place a story layer of its name.
    #[test]
    fn a_slide_moves_the_characters_char_and_drops_the_one_in_its_slot() {
        let mut standing = Vec::new();
        let mut left = chara("a");
        if let Command::Char { place, .. } = &mut left {
            *place = Some(200.0);
        }
        for command in [left, chara("b")] {
            stand(&mut standing, &command, 0);
        }
        let leave = Command::SlotLeave {
            name: "a".to_owned(),
            x: 400.0,
        };
        let slide = Command::Layer {
            parent: Some("chara".to_owned()),
            id: "a".to_owned(),
            src: None,
            position: Some([400.0, 600.0]),
            center: None,
            scale: Some(1.0),
            rotate: None,
            opacity: None,
            ms: 1000,
            accel: -1,
            mask: None,
        };
        stand(&mut standing, &leave, 0);
        stand(&mut standing, &slide, 0);
        assert_eq!(standing.len(), 1);
        assert!(
            matches!(&standing[0].0, Command::Char { name, place: Some(400.0), .. } if name == "a")
        );
    }
}
