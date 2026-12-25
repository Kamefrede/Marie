//! The page a high skip shows next. The script runs on past it while its pictures load, so what it shows is kept here.

use std::collections::BTreeMap;
use std::mem::swap;
use std::ops::Range;

use natives::{Command, Wait};
use scene::Micros;

use crate::screens::Screens;
use crate::skip_pass::{Asked, Frozen};
use crate::{
    Back, Camera, Chara, Engine, Pictures, ReaderWait, Shake, StandIn, Story, Window,
    nested_textures,
};

struct Stage {
    back: Option<Back>,
    cg_filter: Option<gfx::Filter>,
    stands_in: Option<StandIn>,
    cg_blur: Option<f32>,
    cg_src: Option<String>,
    chara_filter: Option<gfx::Filter>,
    stories: BTreeMap<(String, Option<String>), Story>,
    charas: Vec<Chara>,
    camera: Camera,
    shake: Option<Shake>,
}

pub struct Landing {
    stage: Stage,
    passed: Vec<Command>,
    asked: Vec<Asked>,
    window: Option<Window>,
    shows: Frozen,
    unsplit: Option<Range<usize>>,
}

impl Landing {
    pub fn textures(&self, textures: &mut Vec<gfx::TextureId>) {
        let stories = self.stage.stories.values().flat_map(|story| {
            let svg = story.svg.iter().flat_map(|svg| svg.pictures.values());
            story.base.iter().chain(svg)
        });
        let layers = self.stage.back.iter().flat_map(Back::pictures);
        let charas = self.stage.charas.iter().map(|chara| &chara.shown);
        nested_textures(layers.chain(stories).chain(charas), textures);
    }
}

impl Engine<'_> {
    pub fn keep_page(&mut self) {
        if self.passing.landing.is_some()
            || self.passing.frozen.is_none()
            || !self.flies()
            || !self.stands_on_page()
        {
            return;
        }
        let asked = self.passing.passed.iter();
        let asked = asked.filter_map(|command| self.asked(command)).collect();
        let window =
            (self.message_window.shown() && !self.window.hidden).then(|| self.window.clone());
        let shown_to = if window.is_some() { self.reveal_to } else { 0 };
        let frozen = self.passing.frozen.take();
        let shows = Frozen {
            layers: Vec::new(),
            window: Vec::new(),
            page: self.shown(),
            screen: self.screen(),
            reveal: scene::text::Reveal {
                from: shown_to.min(self.reveal_from),
                to: shown_to,
                progress: 1.0,
            },
            alpha: if window.is_some() { 1.0 } else { 0.0 },
            colour: self.text_colour(),
            boxes: self.text_boxes(),
            name: self.name().map(str::to_owned),
        };
        self.passing.frozen = frozen;
        self.passing.reached = Some(Landing {
            stage: self.stage_now(),
            passed: self.passing.passed.clone(),
            asked,
            window,
            shows,
            unsplit: self
                .screens
                .unsplit
                .then_some(self.reveal_from..self.segment_to),
        });
    }

    pub fn stands_on_page(&self) -> bool {
        self.held.is_empty()
            && self.stopped.is_none()
            && self.rest == Some(Wait::Key)
            && self.reader_wait == ReaderWait::Advance
    }

    pub fn land(&mut self, time: Micros, pictures: &mut impl Pictures) {
        if !self.flies() {
            self.passing.landing = None;
        }
        if let Some(landing) = self.passing.landing.take() {
            self.show_or_keep(landing, time, pictures);
        }
    }

    pub fn show_or_keep(
        &mut self,
        mut landing: Landing,
        time: Micros,
        pictures: &mut impl Pictures,
    ) {
        if self.lay_out(&mut landing, time, pictures) {
            self.split_landing(&mut landing);
            self.passing.frozen = Some(landing.shows);
        } else {
            self.passing.landing = Some(landing);
        }
    }

    fn split_landing(&mut self, landing: &mut Landing) {
        let (Some(segment), Some(fonts)) = (landing.unsplit.take(), &mut self.run.fonts) else {
            return;
        };
        let page = &landing.shows.page;
        let screens = Screens::split(fonts, self.exec, &page.messages, page.column, page.style);
        let end = screens.end_in(&segment);
        landing.shows.screen = screens.at(end);
        if landing.window.is_some() {
            landing.shows.reveal.to = end;
        }
    }

    /// False while a picture of it loads.
    fn lay_out(
        &mut self,
        landing: &mut Landing,
        time: Micros,
        pictures: &mut impl Pictures,
    ) -> bool {
        let mut whole = true;
        for asked in &landing.asked {
            whole &= asked.landed(pictures);
        }
        if !whole {
            return false;
        }
        if let Some(window) = &landing.window {
            let missing = &mut self.run.missing;
            let art = self
                .message_window
                .whole_art(self.frame, window, pictures, missing);
            let Some(art) = art else {
                return false;
            };
            landing.shows.window = art;
        }
        // Only the page a skip stops on reports its missing pictures.
        let missing = self.run.missing.len();
        self.swap_stage(&mut landing.stage);
        for command in &landing.passed {
            whole &= self.fetch(command, time, pictures);
        }
        self.end_finished(time);
        landing.shows.layers = self.stage_layers(time);
        self.swap_stage(&mut landing.stage);
        self.run.missing.truncate(missing);
        whole && self.copies_baked(&landing.shows.layers)
    }

    /// Running changes stand at their ends, as a skip shows them.
    fn stage_now(&self) -> Stage {
        let mut stories = self.stories.clone();
        stories.retain(|_, story| story.leave.is_none());
        for story in stories.values_mut() {
            story.change = None;
        }
        let mut charas = self.charas.clone();
        for chara in &mut charas {
            chara.leaving = None;
        }
        Stage {
            back: self.back.clone(),
            cg_filter: self.cg_filter,
            stands_in: self.stands_in,
            cg_blur: self.cg_blur,
            cg_src: self.cg_src.clone(),
            chara_filter: self.chara_filter,
            stories,
            charas,
            camera: self.camera.clone(),
            shake: self.shake,
        }
    }

    const fn swap_stage(&mut self, stage: &mut Stage) {
        swap(&mut self.back, &mut stage.back);
        swap(&mut self.cg_filter, &mut stage.cg_filter);
        swap(&mut self.stands_in, &mut stage.stands_in);
        swap(&mut self.cg_blur, &mut stage.cg_blur);
        swap(&mut self.cg_src, &mut stage.cg_src);
        swap(&mut self.chara_filter, &mut stage.chara_filter);
        swap(&mut self.stories, &mut stage.stories);
        swap(&mut self.charas, &mut stage.charas);
        swap(&mut self.camera, &mut stage.camera);
        swap(&mut self.shake, &mut stage.shake);
    }
}
