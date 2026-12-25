//! The pictures a skip passes: one that a later command of the same frame replaces is never asked for. A high skip
//! keeps the last whole scene ([`Frozen`]) on screen until a page's pictures are all in.

use scene::{Content, Layer, Mask, Micros, Tween};
use trace::Sink;
use vm::Stop;

use crate::skip_landing::Landing;
use crate::{
    Back, Engine, LOOKAHEAD_BUDGET, MaskError, Pictures, Reach, SKIP_HIGH_PAGES, Shown, Silent,
    StandIn, back_source, cg_name, config, layer_source,
};
use natives::{Command, LayerSource, Wait};

struct Passed;

impl Pictures for Passed {
    fn picture(&mut self, _: &str) -> Result<Option<Layer>, String> {
        Ok(Some(empty()))
    }

    fn mask(&mut self, _: &str) -> Result<Option<Mask>, MaskError> {
        Err(MaskError::Passed)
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
        standard: None,
    }
}

fn replaces(later: &Command, earlier: &Command) -> bool {
    let background = matches!(later, Command::Cg { .. } | Command::Movie { .. });
    match earlier {
        Command::Cg { .. }
        | Command::Movie { .. }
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

pub struct Frozen {
    pub layers: Vec<Layer>,
    pub window: Vec<Layer>,
    pub page: scene::page::Shown,
    pub screen: Option<std::ops::Range<usize>>,
    pub reveal: scene::text::Reveal,
    pub alpha: f32,
    pub colour: [f32; 3],
    pub boxes: scene::text::Boxes,
    pub name: Option<String>,
}

pub enum Asked {
    Back(String),
    Layer(LayerSource),
    Chara {
        name: String,
        dress: String,
        expression: String,
    },
}

impl Asked {
    /// True once the load has ended, failed or not.
    pub fn landed(&self, pictures: &mut impl Pictures) -> bool {
        match self {
            Self::Back(name) => !matches!(back_source(name, 0, pictures), Ok(None)),
            Self::Layer(src) => !matches!(layer_source(src, None, 0, pictures), Ok(None)),
            Self::Chara {
                name,
                dress,
                expression,
            } => !matches!(pictures.chara(name, dress, expression), Ok(None)),
        }
    }
}

#[derive(Default)]
pub struct Passing {
    pub passed: Vec<Command>,
    /// The frame the first held command was first refused on.
    pub held_since: Option<u64>,
    /// What this frame still issues.
    coming: Option<Vec<Command>>,
    frame_run: u32,
    /// The last frame ended on a page whose pictures were not all in: the skip shows it before it runs on.
    pub page_waits: bool,
    pub landing: Option<Landing>,
    pub reached: Option<Landing>,
    pub frozen: Option<Frozen>,
    /// The page waits for its filtered copies.
    pub bakes: bool,
    pub ahead_due: bool,
}

impl Passing {
    pub fn start_run(&mut self, run: u32) {
        self.frame_run = run;
        if run == 1 {
            self.coming = None;
        }
    }

    pub fn issued(&mut self, count: usize) {
        if let Some(coming) = &mut self.coming {
            coming.drain(..count.min(coming.len()));
        }
    }

    pub const fn standing(&self) -> bool {
        !self.passed.is_empty()
    }

    pub const fn page_loads(&self) -> bool {
        self.page_waits && self.standing()
    }
}

impl Engine<'_> {
    /// None under a high skip: the memory card is busy with the page the skip stands on.
    pub fn shown_ahead(&self, runs: &[Vec<Command>]) -> Vec<Command> {
        if !self.skip.on || !self.skips_high() {
            return runs.concat();
        }
        Vec::new()
    }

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
                    self.skips_high()
                        && self.passes_message(page, self.label_at(self.story_ip(vm.call_ips())))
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

    /// True when the skip runs through pages without waiting for their pictures.
    pub fn flies(&self) -> bool {
        self.skip.on
            && self.skip.reach != Reach::Choice
            && self.skips_high()
            && self.restoring == 0
            && !self.in_a_screen()
    }

    fn flies_past(&mut self) -> bool {
        if !self.flies() {
            return false;
        }
        if self.passes_message(None, None) {
            return true;
        }
        if self.passing.coming.is_none() && !self.held.iter().any(|held| message(held).is_some()) {
            self.passing.coming = Some(self.frame_ahead(SKIP_HIGH_PAGES));
        }
        let mut label = self.label();
        for command in self.held.iter().chain(self.passing.coming.iter().flatten()) {
            match command {
                Command::Label { name } => {
                    label = self.exec.labels.iter().find(|label| label.name == *name);
                }
                Command::Message(index) => return self.message_read(label, *index),
                _ => {}
            }
        }
        self.passes_message(self.page.last().copied(), self.label())
    }

    pub fn waits_for_passed(&mut self) -> bool {
        if self.passing.frozen.is_none() || !self.passing.standing() {
            return false;
        }
        let Some(first) = self.held.front() else {
            return false;
        };
        if !matches!(first, Command::Movie { .. }) && self.flies_past() {
            return false;
        }
        self.passing
            .passed
            .retain(|passed| !self.held.iter().any(|held| replaces(held, passed)));
        self.passing.standing()
    }

    pub fn stops_for_passed(&self, stop: &Stop<Wait>) -> bool {
        self.passing.frozen.is_some()
            && self.passing.standing()
            && !(*stop == Stop::Wait(Wait::Movie) && self.film_passed())
            && !matches!(
                stop,
                Stop::Wait(
                    Wait::Key
                        | Wait::Time(_)
                        | Wait::Layers
                        | Wait::Layer { .. }
                        | Wait::Effect
                        | Wait::Transition
                )
            )
    }

    pub fn film_passed(&self) -> bool {
        let passed = &self.passing.passed;
        passed
            .iter()
            .any(|passed| matches!(passed, Command::Movie { .. }))
    }

    /// The PC ends a skipped film at either speed, so its player is never opened.
    fn passes_film(&self) -> bool {
        self.skip.on
            && self.restoring == 0
            && (self.film_read()
                || self.passes_message(None, None)
                || self.skip.reach == Reach::Choice)
    }

    /// A film that no message in sight follows is loaded, since the skip may stop at it.
    pub fn passes_film_ahead(&self, ahead: &[Command], at: usize) -> bool {
        if !self.skip.on {
            return false;
        }
        if self.skip.reach == Reach::Choice {
            return true;
        }
        let label = ahead[..at].iter().rev().find_map(|command| match command {
            Command::Label { name } => self.exec.labels.iter().find(|label| label.name == *name),
            _ => None,
        });
        let after = ahead[at..].iter().find_map(message);
        after.is_some() && self.passes_message(after, label.or_else(|| self.label()))
    }

    pub fn page_comes(&self) -> bool {
        self.passing.frozen.is_some()
            && (self.passing.standing() || self.passing.bakes)
            && !self.flies()
    }

    pub fn freeze(&mut self) {
        if self.passing.frozen.is_some() || !self.flies() || self.passing.standing() {
            return;
        }
        self.passing.frozen = Some(Frozen {
            layers: self.scene.layers[..self.scene.staged.min(self.scene.layers.len())].to_vec(),
            window: self.scene.window.clone(),
            page: self.shown(),
            screen: self.screen(),
            reveal: self.reveal(),
            alpha: self.text_alpha(),
            colour: self.text_colour(),
            boxes: self.text_boxes(),
            name: self.name().map(str::to_owned),
        });
    }

    pub fn thaw(&mut self, time: Micros) {
        let whole = !self.passing.standing() && self.held.is_empty();
        self.passing.bakes = whole && self.passing.frozen.is_some() && !self.jump_covers() && {
            let layers = self.stage_layers(time);
            !self.copies_baked(&layers)
        };
        if self.jump_covers() || whole && !self.passing.bakes {
            self.passing.frozen = None;
            self.passing.landing = None;
        }
    }

    pub fn drawn_frozen(&self) -> Option<&Frozen> {
        let frozen = self.passing.frozen.as_ref();
        frozen.filter(|_| !self.story_covered())
    }

    pub fn asked(&self, command: &Command) -> Option<Asked> {
        match command {
            Command::Layer { src: Some(src), .. } => Some(Asked::Layer(src.clone())),
            Command::Char {
                name,
                dress,
                expression,
                ..
            } => {
                let dress = dress
                    .as_deref()
                    .or_else(|| self.held_dresses().get(name.as_str()).copied())?;
                Some(Asked::Chara {
                    name: name.clone(),
                    dress: dress.to_owned(),
                    expression: expression.clone(),
                })
            }
            Command::Cg { src, .. } => Some(Asked::Back(cg_name(src, self.cg_blur))),
            Command::Movie { src } => Some(Asked::Back(src.clone())),
            Command::Filter {
                character: false, ..
            } => Some(Asked::Back(cg_name(self.cg_src.as_deref()?, self.cg_blur))),
            _ => None,
        }
    }

    fn passes_message(&self, message: Option<u32>, label: Option<&format::exec::Label>) -> bool {
        self.skip.unread
            || config::get(&self.run.system, "SkipMode") == "all"
            || message.is_some_and(|message| self.message_read(label, message))
    }

    /// The jump to the next choice draws nothing until its end, so it passes every picture.
    fn passes_picture(&mut self, command: &Command) -> bool {
        if matches!(command, Command::Movie { .. }) {
            return self.passes_film();
        }
        if self.flies() && shows_picture(command) && self.flies_past() {
            self.passing.held_since = None;
            return true;
        }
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
                    chara.stands_in = true;
                }
            }
            _ => {
                let old = self.back.take();
                let filter = self.back_filter();
                self.apply_one(time, sink, &mut Passed);
                self.back = old;
                self.stands_in = Some(StandIn { filter });
            }
        }
        self.passing.passed.push(command);
        true
    }

    pub fn replace_passed(&mut self, command: &Command) {
        self.passing
            .passed
            .retain(|passed| !replaces(command, passed));
    }

    pub fn fetch_passed(&mut self, time: Micros, pictures: &mut impl Pictures) {
        // The picture after a skipped film comes with the next frame.
        if self.rest == Some(Wait::Movie) && self.skip.on && self.film_passed() {
            self.passing.page_waits = false;
            return;
        }
        let hidden = self.skip.on && self.skip.reach == Reach::Choice;
        if self.passing.frozen.is_some() && !self.jump_covers() {
            self.fetch_newest(time, pictures);
            return;
        }
        self.passing.page_waits = !self.held.is_empty();
        if hidden || self.passing.page_waits {
            return;
        }
        self.fetch_standing(time, pictures);
        self.passing.page_waits = !self.passing.passed.is_empty();
    }

    fn fetch_newest(&mut self, time: Micros, pictures: &mut impl Pictures) {
        self.passing.page_waits = false;
        let reached = self.passing.reached.take();
        if self.flies() && self.held.is_empty() && self.stopped.is_none() {
            if let Some(reached) = reached {
                if self.stands_on_page() {
                    self.fetch_standing(time, pictures);
                }
                self.show_or_keep(reached, time, pictures);
            }
            return;
        }
        self.passing.landing = None;
        self.fetch_standing(time, pictures);
        let held: Vec<Asked> = self
            .held
            .iter()
            .enumerate()
            .filter(|&(at, command)| {
                !self
                    .held
                    .iter()
                    .skip(at + 1)
                    .any(|later| replaces(later, command))
            })
            .filter_map(|(_, command)| self.asked(command))
            .collect();
        for asked in held {
            asked.landed(pictures);
        }
    }

    fn fetch_standing(&mut self, time: Micros, pictures: &mut impl Pictures) {
        for command in std::mem::take(&mut self.passing.passed) {
            if !self.fetch(&command, time, pictures) {
                self.passing.passed.push(command);
            }
        }
    }

    /// False while it loads.
    pub fn fetch(&mut self, command: &Command, time: Micros, pictures: &mut impl Pictures) -> bool {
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
                if let Some(dress) = dress
                    && let Ok(Some(layer)) = pictures.chara(name, dress, expression)
                    && !self.baked_through(vec![layer], self.chara_filter)
                {
                    return false;
                }
                self.chara(&stands, time, pictures)
            }
            Command::Movie { src } => {
                match self.cg_source(src, None, time, pictures) {
                    Ok(None) => return false,
                    Ok(Some(mut back)) => {
                        if let Some(film) = back.flat_mut() {
                            film.start_movie(time);
                            film.play_once();
                            film.end_movie(time);
                        }
                        self.show_back(Some(back));
                    }
                    Err(error) => self.run.missing.push((self.frame, error)),
                }
                true
            }
            _ => {
                let Some(src) = self.cg_src.clone() else {
                    return true;
                };
                match self.cg_source(&src, self.cg_blur, time, pictures) {
                    Ok(None) => return false,
                    Ok(back) => {
                        let shown = back.iter().flat_map(Back::pictures).cloned().collect();
                        if !self.baked_through(shown, self.cg_filter) {
                            return false;
                        }
                        self.show_back(back);
                    }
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
