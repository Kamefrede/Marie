use std::collections::{HashMap, VecDeque};

use format::exec::Exec;
use natives::{Command, Wait};
use saves::Save;
use saves::slot::{self, Head, Slot, Store};

use scene::Micros;

use crate::{Audio, Engine, GLOBAL, Mode, Pictures, ReaderWait, frame_time};

const LOAD_RISE_MS: u32 = 1000;
const EFFECT_CUT_MS: u32 = 300;
const LOAD_EFFECT_OUT_MS: u32 = 1000;
const LOAD_MUSIC_OUT_S: f32 = 0.3;
const LOAD_VOICE_OUT_MS: u32 = 500;
/// The PC restarts the sounds when the script resumes, after the message window's 300 ms hide.
pub const LOAD_START_MS: u32 = 300;
pub const LOAD_FADE_IN: Micros = 500_000;
/// The longest the black waits for exact copies: the PC's own fade in begins then.
pub const LOAD_EXACT_MS: u32 = 739;

/// Keeps only the commands a load needs to rebuild the screen and the sound. A `<shake>` or a `<sestop>` fade still
/// running is not kept, so a load starts from a still screen.
pub fn stand(standing: &mut Vec<(Command, Micros)>, command: &Command, time: Micros) {
    let snapped = match command {
        Command::Cg { src, .. } | Command::Movie { src } => {
            let camera_reset = matches!(command, Command::Cg { .. });
            standing.retain(|(kept, _)| match kept {
                // The engine keeps the story layers over a new picture.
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
        // `_ms_out` shows the window again, and the PC's save holds that flag.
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

/// A `<layer parent='chara'>` moves the character it names. A [`Command::SlotLeave`] drops the other character at its
/// x.
fn fold_layer(standing: &mut Vec<(Command, Micros)>, command: &Command) -> Option<Command> {
    match command {
        Command::SlotLeave { name, x } => {
            // A character's dressless `<char>` may hold an earlier place, so the last one counts.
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

/// The slot's own stop cuts nothing on the PC, so the old effect fades out under the restarted one.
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

/// The PC's load plays the track at full volume whatever the save holds.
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

/// Each target keeps its last two setters: the later one's tween starts where the earlier one's ends.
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
    // A character whose first `<char>` found no picture keeps the screen's centre, so a load needs that `<char>` too.
    standing.retain(|(kept, _)| !named(kept) || dressless(kept));
    standing.push((folded, time));
}

/// The code itself is left out: it is 3 MB, which the Vita would hash at each save.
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
    /// On an error the slot's old file stands.
    pub fn save_slot(
        &self,
        store: &mut impl Store,
        slot: Slot,
        comment: String,
    ) -> Result<(), String> {
        self.store_save(store, slot, comment, &self.save()?)
    }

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

    pub fn load_slot(
        &mut self,
        store: &impl Store,
        slot: Slot,
        pictures: &mut impl Pictures,
    ) -> Result<(), String> {
        let (_, save) = slot::load(store, slot)?;
        self.load(save, pictures)
    }

    /// Works only where the PC's save menu can open: at a key wait or an open choice, the segment shown whole.
    pub fn save(&self) -> Result<Save, String> {
        // A stop not settled yet still has commands to apply, or a window's hide that holds the script.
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

    pub(crate) fn keep_standing(&mut self, command: &Command, time: Micros) {
        let started = match command {
            Command::Camera { .. } => time + self.camera.ahead,
            _ => time,
        };
        self.replace_passed(command);
        stand(&mut self.standing, command, started);
    }

    /// The PC ends the jump to the next choice by restoring the sound as a load does.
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

    /// A load's camera starts with no lead, so its tweens move to the frame clock.
    fn standing_on_the_frame_clock(&self) -> Vec<(Command, Micros)> {
        let mut standing = self.standing.clone();
        for (command, start) in &mut standing {
            if matches!(command, Command::Camera { .. }) {
                *start = start.saturating_sub(self.camera.ahead);
            }
        }
        standing
    }

    /// Global (class 3) variables keep their current values, as on the PC. On an error the engine runs on as before.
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
        // A button held through the load lifts with no click, as on the PC.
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
