//! The pictures a skip passes: one a later command of the same frame replaces is never on screen, so it leaves its
//! state and its marks and is never asked for. Only the page a frame ends on waits for its pictures.

use scene::{Content, Layer, Mask, Micros, Tween};
use trace::Sink;
use vm::Stop;

use crate::{
    Engine, LOOKAHEAD_BUDGET, MaskError, Pictures, Reach, SKIP_HIGH_PAGES, Shown, Silent, config,
    layer_source,
};
use natives::{Command, Wait};

/// Every picture empty and none asked for.
struct Passed;

impl Pictures for Passed {
    fn picture(&mut self, _: &str) -> Result<Option<Layer>, String> {
        Ok(Some(empty()))
    }

    fn mask(&mut self, _: &str) -> Result<Option<Mask>, MaskError> {
        Err(MaskError::Absent)
    }

    fn chara(&mut self, _: &str, _: &str, _: &str) -> Result<Option<Layer>, String> {
        Ok(Some(empty()))
    }
}

const fn empty() -> Layer {
    Layer {
        content: Content::Picture(Vec::new()),
        scale: [1.0; 2],
        turn: 0.0,
        offset: [0.0; 2],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
        filter: None,
    }
}

/// Whether `later` takes the picture `earlier` shows off the screen.
fn replaces(later: &Command, earlier: &Command) -> bool {
    let background = matches!(later, Command::Cg { .. } | Command::Movie { .. });
    match earlier {
        Command::Cg { .. }
        | Command::Filter {
            character: false, ..
        } => background,
        Command::Char { name, .. } => match later {
            Command::Char { name: other, .. } => other == name,
            Command::CharClear { name: cleared, .. } => {
                cleared.as_ref().is_none_or(|cleared| cleared == name)
            }
            _ => background,
        },
        Command::Layer { parent, id, .. } => match later {
            Command::Layer {
                parent: over,
                id: other,
                src: Some(_),
                ..
            } => over == parent && other == id,
            Command::LayerClear {
                parent: over,
                id: cleared,
                ..
            } => over == parent && cleared.as_ref().is_none_or(|cleared| cleared == id),
            _ => false,
        },
        _ => false,
    }
}

const fn shows_picture(command: &Command) -> bool {
    matches!(
        command,
        Command::Cg { .. }
            | Command::Char { .. }
            | Command::Layer { src: Some(_), .. }
            | Command::Filter {
                character: false,
                ..
            }
    )
}

/// What a skip knows of the pictures it passes.
#[derive(Default)]
pub struct Passing {
    /// The commands passed without their pictures, none replaced yet.
    passed: Vec<Command>,
    /// The frame the first held command was first refused on.
    pub held_since: Option<u64>,
    /// What this frame still issues, read when the skip first meets a picture.
    coming: Option<Vec<Command>>,
    /// The runs of the script this frame made.
    frame_run: u32,
    /// Whether the last frame ended on a page whose pictures were not all in: the skip shows it before it runs on.
    pub page_waits: bool,
}

impl Passing {
    pub fn start_run(&mut self, run: u32) {
        self.frame_run = run;
        if run == 1 {
            self.coming = None;
        }
    }

    /// Takes the `count` commands the script issued off those still coming.
    pub fn issued(&mut self, count: usize) {
        if let Some(coming) = &mut self.coming {
            coming.drain(..count.min(coming.len()));
        }
    }

    /// Whether a passed picture still stands.
    pub const fn standing(&self) -> bool {
        !self.passed.is_empty()
    }

    /// Whether the page the last frame ended on still loads a picture the skip had passed.
    pub const fn page_loads(&self) -> bool {
        self.page_waits && self.standing()
    }
}

impl Engine<'_> {
    /// The commands whose pictures the lookahead asks for, of the `runs` it read: a skip's next frame shows only the page
    /// it ends on, and the jump to the next choice none.
    pub fn shown_ahead(&self, runs: &[Vec<Command>]) -> Vec<Command> {
        if !self.skip.on || !self.skips_high() {
            return runs.concat();
        }
        if self.skip.reach == Reach::Choice {
            return Vec::new();
        }
        let mut shown: Vec<Command> = Vec::new();
        for command in self.frame_ahead(SKIP_HIGH_PAGES) {
            shown.retain(|earlier| !replaces(&command, earlier));
            shown.push(command);
        }
        shown
    }

    /// The commands a skipping frame still issues when it may run the script `runs` more times.
    pub fn frame_ahead(&self, runs: u32) -> Vec<Command> {
        let mut commands = Vec::new();
        let mut at = match &self.stopped {
            Some(Stop::Wait(wait)) => Some(wait.clone()),
            Some(_) => None,
            None => self.rest.clone(),
        };
        let mut vm = self.vm.clone();
        let mut natives = self.natives.speculative(Vec::new());
        natives.standing = self.standing();
        let mut page = self.held.iter().rev().find_map(message);
        page = page.or_else(|| self.page.last().copied());
        for _ in 0..runs {
            let passes = match at {
                Some(Wait::Key) => {
                    self.skips_high() && self.passes_message(page, self.label_at(vm.ip()))
                }
                Some(
                    Wait::Time(_)
                    | Wait::Layers
                    | Wait::Layer { .. }
                    | Wait::Effect
                    | Wait::Transition,
                ) => true,
                _ => false,
            };
            if !passes {
                break;
            }
            let Ok(stop) = vm.run(&mut natives, &mut Silent, LOOKAHEAD_BUDGET) else {
                break;
            };
            for command in &natives.commands {
                natives.standing.take(command);
                page = message(command).or(page);
            }
            commands.append(&mut natives.commands);
            at = match stop {
                Stop::Wait(wait) => Some(wait),
                Stop::Budget | Stop::End => None,
            };
        }
        commands
    }

    fn passes_message(&self, message: Option<u32>, label: Option<&format::exec::Label>) -> bool {
        self.skip.unread
            || config::get(&self.run.system, "SkipMode") == "all"
            || message
                .zip(self.mark_of(label))
                .is_some_and(|(message, mark)| message <= mark)
    }

    /// Whether the skip replaces the picture of `command`, the first held one, before a frame shows it. The jump to the
    /// next choice draws nothing until its end, so it passes every picture and [`Engine::fetch_passed`] asks for those
    /// left standing.
    fn passes_picture(&mut self, command: &Command) -> bool {
        if !self.skip.on
            || self.restoring > 0
            || self.passing.held_since.is_some()
            || !shows_picture(command)
        {
            return false;
        }
        if self.skip.reach == Reach::Choice {
            return true;
        }
        if self
            .held
            .iter()
            .skip(1)
            .any(|later| replaces(later, command))
        {
            return true;
        }
        if self.passing.page_waits {
            return false;
        }
        if self.passing.coming.is_none() {
            self.passing.coming = Some(self.frame_ahead(SKIP_HIGH_PAGES - self.passing.frame_run));
        }
        self.passing
            .coming
            .iter()
            .flatten()
            .any(|later| replaces(later, command))
    }

    /// Applies the first held command without its picture when the skip passes it. What it would change stays on screen
    /// as it was, for the frames the page the skip ends on takes to load.
    pub fn pass_picture(&mut self, time: Micros, sink: &mut impl Sink) -> bool {
        let Some(command) = self.next_held().filter(|_| time >= self.hidden_at) else {
            return false;
        };
        if !self.passes_picture(&command) {
            return false;
        }
        match &command {
            Command::Layer { parent, id, .. } => {
                let key = (id.clone(), parent.clone());
                let old = self
                    .stories
                    .get_mut(&key)
                    .map(|story| (story.base.take(), story.svg.take()));
                self.apply_one(time, sink, &mut Passed);
                if let Some(story) = self.stories.get_mut(&key) {
                    (story.base, story.svg) = old.unwrap_or_default();
                    story.change = None;
                }
            }
            Command::Char { name, .. } => {
                self.apply_one(time, sink, &mut Passed);
                if let Some(chara) = self.charas.iter_mut().find(|chara| chara.name == *name)
                    && let Some(old) = chara.leaving.take()
                {
                    chara.shown = old;
                }
            }
            _ => {
                let old = self.back.take();
                self.apply_one(time, sink, &mut Passed);
                self.back = old;
            }
        }
        self.passing.passed.push(command);
        true
    }

    /// Forgets the passed pictures `command` replaced.
    pub fn replace_passed(&mut self, command: &Command) {
        self.passing
            .passed
            .retain(|passed| !replaces(command, passed));
    }

    /// Asks for the passed pictures nothing replaced once the skip shows them: those the jump to the next choice ends
    /// on, and those of a skip that stopped short of where [`Engine::frame_ahead`] saw it go.
    pub fn fetch_passed(&mut self, time: Micros, pictures: &mut impl Pictures) {
        let hidden = self.skip.on && self.skip.reach == Reach::Choice;
        self.passing.page_waits = !self.held.is_empty();
        if hidden || self.passing.page_waits {
            return;
        }
        for command in std::mem::take(&mut self.passing.passed) {
            if !self.fetch(&command, time, pictures) {
                self.passing.passed.push(command);
            }
        }
        self.passing.page_waits = !self.passing.passed.is_empty();
    }

    /// Puts the picture of `command` where its state already stands; false while it loads.
    fn fetch(&mut self, command: &Command, time: Micros, pictures: &mut impl Pictures) -> bool {
        match command {
            Command::Layer {
                parent,
                id,
                src: Some(src),
                ..
            } => {
                let found = layer_source(src, self.chara_filter, time, pictures);
                let Some(story) = self.stories.get_mut(&(id.clone(), parent.clone())) else {
                    return true;
                };
                match found {
                    Ok(None) => return false,
                    Ok(Some(Shown::Flat(layer))) => (story.base, story.svg) = (Some(layer), None),
                    Ok(Some(Shown::Svg(svg))) => (story.base, story.svg) = (None, Some(svg)),
                    Err(error) => self
                        .run
                        .missing
                        .push((self.frame, format!("layer {id}: {error}"))),
                }
                true
            }
            Command::Char {
                name,
                dress,
                expression,
                ..
            } => {
                let stands = Command::Char {
                    name: name.clone(),
                    dress: dress.clone(),
                    expression: expression.clone(),
                    place: None,
                    ms: 0,
                };
                self.chara(&stands, time, pictures)
            }
            _ => {
                let Some(src) = self.cg_src.clone() else {
                    return true;
                };
                match self.cg_source(&src, self.cg_blur, time, pictures) {
                    Ok(None) => return false,
                    Ok(back) => self.back = back,
                    Err(error) => self.run.missing.push((self.frame, error)),
                }
                true
            }
        }
    }
}

const fn message(command: &Command) -> Option<u32> {
    match command {
        Command::Message(index) => Some(*index),
        _ => None,
    }
}
