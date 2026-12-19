//! Saving and loading the engine: one place, so the save follows the engine's wait state as it changes.

use natives::{Command, Wait};
use saves::Save;

use crate::{Engine, Mode, Pictures, ReaderWait};

/// Keeps `standing` to the commands that rebuild the screen and the music once `command` is applied: a `<cg>` starts
/// the screen afresh, the clears drop what they clear, and the music keeps its last `<sound>`.
pub fn stand(standing: &mut Vec<Command>, command: &Command) {
    let snapped = match command {
        Command::Cg { src, .. } => {
            standing.retain(|kept| matches!(kept, Command::Sound { .. }));
            Command::Cg {
                src: src.clone(),
                mask: None,
                ms: 0,
            }
        }
        Command::LayerClear => {
            standing.retain(|kept| !matches!(kept, Command::Layer { .. } | Command::Char { .. }));
            return;
        }
        Command::CharClear => {
            standing.retain(|kept| !matches!(kept, Command::Char { .. }));
            return;
        }
        Command::Layer { .. } | Command::Char { .. } => {
            let mut snapped = command.clone();
            if let Command::Layer { ms, .. } | Command::Char { ms, .. } = &mut snapped {
                *ms = 0;
            }
            snapped
        }
        Command::Sound { src: Some(_), .. } => {
            standing.retain(|kept| !matches!(kept, Command::Sound { .. }));
            command.clone()
        }
        Command::Sound { src: None, .. } => command.clone(),
        Command::MusicStop { .. } => {
            standing.retain(|kept| !matches!(kept, Command::Sound { .. }));
            return;
        }
        Command::Message(_)
        | Command::MessageClear
        | Command::MessageOut
        | Command::MessageAlign { .. }
        | Command::Speaker { .. }
        | Command::Voice { .. }
        | Command::Se { .. } => return,
    };
    standing.push(snapped);
}

impl Engine<'_> {
    /// The engine as a save, at a key wait or an open choice: where the PC's save menu can open, every command the
    /// script issued is applied and no transition runs.
    ///
    /// # Errors
    /// Anywhere else.
    pub fn save(&self) -> Result<Save, String> {
        if self.rest != Some(Wait::Key) && self.choice().is_none() {
            return Err(format!(
                "frame {}: a save is taken at a key wait or a choice",
                self.frame
            ));
        }
        Ok(Save {
            frame: self.frame,
            choice_focus: u32::try_from(self.choice_focus).unwrap_or(0),
            vm: self.vm.state(),
            natives: self.natives.state(),
            page: self.page.clone(),
            speaker: self.speaker.clone(),
            scene: self.standing.clone(),
        })
    }

    /// Continues from `save` in place of the fresh start, in [`Engine::mode`] as set: the script where it was, the
    /// screen and music rebuilt by name over the next steps without trace events or lateness, and the lookahead run
    /// again so the platform prepares the page's next messages.
    ///
    /// # Errors
    /// When the save was made with another script.
    pub fn load(&mut self, save: Save, pictures: &mut impl Pictures) -> Result<(), String> {
        self.vm
            .restore(&save.vm)
            .map_err(|error| error.to_string())?;
        self.natives.restore(save.natives);
        let at_choice = self.choice().is_some();
        self.frame = save.frame;
        self.reader_wait = if self.mode == Mode::Play && !at_choice {
            ReaderWait::Advance
        } else {
            ReaderWait::None
        };
        self.rest = Some(if at_choice {
            Wait::Unanswered
        } else {
            Wait::Key
        });
        self.choice_focus = save.choice_focus as usize;
        self.page = save.page;
        self.speaker = save.speaker;
        self.title_done = true;
        self.title = None;
        self.restoring = save.scene.len();
        self.held = save.scene.into();
        self.ahead = self.look_ahead(pictures);
        Ok(())
    }
}
