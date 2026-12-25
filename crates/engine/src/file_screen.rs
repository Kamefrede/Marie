//! The Save and Load screen, six slots a page.

use gfx::{Blend, TextureId};
use saves::slot::{Kind, SLOTS, Slot, State, THUMB_HEIGHT, THUMB_WIDTH};
use scene::screen::{Paint, Placed};
use scene::text::Label;
use scene::{Content, Ease, Layer, Micros, Tile, Tween};

use crate::dialog::{Buttons, Dialog, SCALE, TOP, to_display};
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe, Upload};

pub const SVG: &str = "screen/file/file.svg";
pub const PER_PAGE: u32 = 6;
pub const PAGES: u32 = SLOTS / PER_PAGE;
/// The story slots, then a page of quick slots and a page of auto slots.
pub const LOAD_PAGES: u32 = PAGES + 2;
pub const QUICK_PAGE: u32 = PAGES;
pub const AUTO_PAGE: u32 = PAGES + 1;
pub const MASK_MS: u32 = 500;
pub const OPEN_MASK: &str = "center1";
pub const CLOSE_MASK: &str = "center2";
pub const LOAD_BLACK: Micros = 500_000;
const PULSE_HALF: Micros = 1_000_000;
const HOVER: Micros = 300_000;
const AWAY: Micros = 1_000_000;
const SLIDE: Micros = 500_000;
const SLIDE_FROM: f32 = 1024.0;
/// In the page's units. The SVG's own pictures sit 520 px apart, but the PC draws the slots 522 apart.
const SLOT_STEP: [f32; 2] = [522.0 * 0.8, 164.0 * 0.8];
/// The template's hit box, which is the first slot's place.
const HIT: &str = "hit";
const CURSOR: &str = "./cursor.png";
const FRAME: &str = "./frame.png";
/// In our label units, sized so the glyph boxes match the PC's.
const NUM_SIZE: u32 = 27;
const DATE_SIZE: u32 = 18;
const COMMENT_SIZE: u32 = 20;
/// Ours: the PC has no such state.
const UNREADABLE: &str = "Unreadable";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Save,
    Load,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// An empty slot in Save mode.
    Save(Slot),
    AskOverwrite(Slot),
    Load(Slot),
    /// This build cannot load the slot's file.
    TellUnreadable(Slot),
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Of the page on show, 0 to 5.
    Slot(u32),
    Prev,
    Next,
    Page(u32),
    Tab(Mode),
    Back,
}

const READIED_A_FRAME: usize = 5;

struct Thumbnail {
    index: u32,
    upload: Upload,
    /// `None` while the platform makes it.
    made: Option<Result<TextureId, String>>,
}

pub struct FileScreen {
    pub mode: Mode,
    /// False over the title, which has no story to save.
    pub can_save: bool,
    pub page: u32,
    pub slots: Vec<State>,
    /// `slots` are out of date, so no slot can be picked until they are read again.
    pub stale: bool,
    /// Slots that show black for their thumbnail: with the 18+ scenes off, a save made where they play.
    pub covered: Vec<bool>,
    pub newest: Option<Slot>,
    buttons: Buttons<Target>,
    /// When the slot took the focus. The pointer entering it does not restart the pulse.
    focused: (u32, Micros),
    /// When a box over the screen took the focus, and the cursor's alpha then.
    away: Option<(Micros, f32)>,
    dialog: Option<Dialog>,
    thumbnails: Vec<Thumbnail>,
    /// The previous page's thumbnails, drawn until the new ones are made.
    leaving: Vec<Upload>,
    reported: Vec<String>,
    /// The layers last drawn, so their pictures stay resident while the screen is open.
    drawn: Vec<Layer>,
    /// The pictures the last draw found, by href.
    resident: Vec<(String, Layer)>,
    readied: usize,
    pub opened: Micros,
    /// The close or the load's black runs from the pick's time.
    pub picked: Option<(Command, Micros)>,
    /// The side the next shown page enters from: -1 the left, 1 the right.
    turn: Option<f32>,
    /// The slide's start and side.
    slide: Option<(Micros, f32)>,
}

impl FileScreen {
    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        let slots =
            (0..PER_PAGE).filter_map(|index| Some((format!("slot{index}"), self.slot_box(index)?)));
        let buttons = self
            .dialog
            .iter()
            .flat_map(|dialog| dialog.boxes([0.0, 0.0]))
            .map(|(id, rect)| (id.to_owned(), rect));
        slots.chain(buttons).collect()
    }

    #[must_use]
    pub fn new(mode: Mode, opened: Micros) -> Self {
        Self {
            mode,
            can_save: true,
            page: 0,
            slots: Vec::new(),
            stale: true,
            covered: Vec::new(),
            newest: None,
            buttons: Buttons::new(Self::targets(), Some(Target::Slot(0)), opened),
            focused: (0, opened),
            away: None,
            dialog: None,
            thumbnails: Vec::new(),
            leaving: Vec::new(),
            reported: Vec::new(),
            drawn: Vec::new(),
            resident: Vec::new(),
            readied: 0,
            opened,
            picked: None,
            turn: None,
            slide: None,
        }
    }

    fn targets() -> impl Iterator<Item = Target> {
        (0..PER_PAGE)
            .map(Target::Slot)
            .chain([
                Target::Prev,
                Target::Next,
                Target::Back,
                Target::Tab(Mode::Save),
                Target::Tab(Mode::Load),
            ])
            .chain((0..LOAD_PAGES).map(Target::Page))
    }

    pub fn load(&mut self, pictures: &mut impl Pictures) -> Result<bool, String> {
        if self.dialog.is_some() {
            return Ok(true);
        }
        let Some(dialog) = Dialog::load(pictures, SVG)? else {
            return Ok(false);
        };
        if dialog.rect(HIT).is_none() {
            return Err(format!("{SVG}: no `{HIT}` rect"));
        }
        self.dialog = Some(dialog);
        Ok(true)
    }

    /// A few pictures a call, so that they do not all become textures on one frame.
    pub fn prepare(&mut self, time: Micros, pictures: &mut impl Pictures) {
        if self.dialog.is_none() {
            let _ = self.load(pictures);
            return;
        }
        self.readied += READIED_A_FRAME;
        self.poll(time, self.readied, pictures, &mut Vec::new());
    }

    fn poll(
        &mut self,
        time: Micros,
        count: usize,
        pictures: &mut impl Pictures,
        failed: &mut Vec<String>,
    ) {
        let Some(dialog) = &self.dialog else {
            return;
        };
        let mut found = std::mem::take(&mut self.resident);
        self.resident = self
            .hrefs(time)
            .into_iter()
            .take(count)
            .filter_map(|href| {
                if let Some(at) = found.iter().position(|(each, _)| *each == href) {
                    return Some(found.swap_remove(at));
                }
                let layer = picture(pictures, dialog, &href, failed)?;
                Some((href, layer))
            })
            .collect();
    }

    pub fn open_at(&mut self, time: Micros) {
        self.opened = time;
        self.buttons = Buttons::new(Self::targets(), Some(Target::Slot(0)), time);
        self.focused = (0, time);
    }

    #[must_use]
    pub const fn focus(&self) -> u32 {
        match self.buttons.focus() {
            Some(Target::Slot(index)) => index,
            _ => 0,
        }
    }

    #[must_use]
    pub const fn pages(mode: Mode) -> u32 {
        match mode {
            Mode::Save => PAGES,
            Mode::Load => LOAD_PAGES,
        }
    }

    /// Numbers count from 1 within the kind.
    #[must_use]
    pub const fn page_slots(page: u32) -> (Kind, std::ops::Range<u32>) {
        match page {
            QUICK_PAGE => (Kind::Quick, 1..PER_PAGE + 1),
            AUTO_PAGE => (Kind::Auto, 1..PER_PAGE + 1),
            _ => (Kind::Save, page * PER_PAGE + 1..(page + 1) * PER_PAGE + 1),
        }
    }

    #[must_use]
    pub const fn slot(&self, index: u32) -> Slot {
        let (kind, numbers) = Self::page_slots(self.page);
        Slot {
            kind,
            number: numbers.start + index,
        }
    }

    #[must_use]
    pub fn slot_offset(index: u32) -> [f32; 2] {
        let column = f32::from(u8::try_from(index % 2).unwrap_or(0));
        let row = f32::from(u8::try_from(index / 2).unwrap_or(0));
        [column * SLOT_STEP[0], row * SLOT_STEP[1]]
    }

    /// In display pixels, `None` before the file is read.
    #[must_use]
    pub fn slot_box(&self, index: u32) -> Option<[f32; 4]> {
        let [left, top, right, bottom] = self.dialog.as_ref()?.rect(HIT)?;
        let [dx, dy] = Self::slot_offset(index);
        let [left, top] = to_display([left + dx, top + dy]);
        let [right, bottom] = to_display([right + dx, bottom + dy]);
        Some([left, top, right, bottom])
    }

    fn target_at(&self, x: f32, y: f32) -> Option<Target> {
        let slot = (0..PER_PAGE).find(|index| {
            self.slot_box(*index)
                .is_some_and(|[left, top, right, bottom]| {
                    (left..right).contains(&x) && (top..bottom).contains(&y)
                })
        });
        if let Some(index) = slot {
            return Some(Target::Slot(index));
        }
        let pages = Self::pages(self.mode);
        self.dialog
            .as_ref()?
            .hits([0.0, 0.0], x, y)
            .find_map(|id| match id {
                "pageprev_btn" => Some(Target::Prev),
                "pagenext_btn" => Some(Target::Next),
                "back_btn" => Some(Target::Back),
                "save_chk" => Some(Target::Tab(Mode::Save)),
                "load_chk" => Some(Target::Tab(Mode::Load)),
                _ => page_of(id).filter(|page| *page < pages).map(Target::Page),
            })
    }

    /// A thumbnail stays uploaded while its slot holds the same save on the same page. The old page shows until the
    /// new thumbnails are made.
    pub fn show(
        &mut self,
        time: Micros,
        page: u32,
        slots: Vec<State>,
        pictures: &mut impl Pictures,
    ) {
        let page = page % Self::pages(self.mode);
        let (kept, stale): (Vec<_>, Vec<_>) = self.thumbnails.drain(..).partition(|thumbnail| {
            let i = thumbnail.index as usize;
            page == self.page
                && self
                    .slots
                    .get(i)
                    .is_some_and(|old| slots.get(i) == Some(old))
        });
        self.leaving
            .extend(stale.into_iter().map(|thumbnail| thumbnail.upload));
        self.thumbnails = kept;
        self.page = page;
        self.slots = slots;
        self.upload_thumbnails(pictures);
        self.poll_thumbnails(pictures);
        self.stale = false;
        self.slide = self.turn.take().map(|side| (time, side));
        self.buttons
            .set(time, Some(Target::Slot(0)), self.buttons.over());
        self.refocus(time);
    }

    const fn refocus(&mut self, time: Micros) {
        let focus = self.focus();
        if self.focused.0 != focus {
            self.focused = (focus, time);
        }
    }

    /// Returns the page the caller must read before the next frame.
    pub fn input(&mut self, time: Micros, input: Input) -> (Option<SystemSe>, Option<u32>) {
        if self.picked.is_some() {
            return (None, None);
        }
        let picked = match input {
            // The PC plays nothing when the pointer enters a slot.
            Input::Hover { x, y } => {
                self.buttons.hover(time, self.target_at(x, y));
                return (None, None);
            }
            Input::Back | Input::Forward | Input::Left | Input::Right => {
                let stops: Vec<Target> = (0..PER_PAGE).map(Target::Slot).collect();
                let moves = self.buttons.step(time, &stops, input.forward());
                self.refocus(time);
                return (moves.then_some(SystemSe::Focus), None);
            }
            Input::Skip
            | Input::Hide
            | Input::Auto
            | Input::Voice
            | Input::Press { .. }
            | Input::Shortcut(_)
            | Input::ScrollUp
            | Input::ScrollDown => {
                return (None, None);
            }
            Input::PagePrev => Target::Prev,
            Input::PageNext => Target::Next,
            Input::Cancel | Input::Menu => Target::Back,
            Input::Confirm => Target::Slot(self.focus()),
            Input::Tap { x, y } => match self.target_at(x, y) {
                Some(target) => target,
                None => return (None, None),
            },
        };
        let pages = Self::pages(self.mode);
        let command = match picked {
            // The PC's arrows do not wrap.
            Target::Prev if self.page == 0 => return (None, None),
            Target::Prev => {
                self.turn = Some(-1.0);
                return (None, Some(self.page - 1));
            }
            Target::Next if self.page + 1 == pages => return (None, None),
            Target::Next => {
                self.turn = Some(1.0);
                return (None, Some(self.page + 1));
            }
            Target::Page(page) => {
                self.turn =
                    (page != self.page).then_some(if page > self.page { 1.0 } else { -1.0 });
                return (None, Some(page));
            }
            // Over the title the PC's Save tab takes no click.
            Target::Tab(mode) if mode == self.mode || (mode == Mode::Save && !self.can_save) => {
                return (None, None);
            }
            Target::Tab(mode) => {
                self.mode = mode;
                self.turn = None;
                let page = if self.page < Self::pages(mode) {
                    self.page
                } else {
                    0
                };
                return (None, Some(page));
            }
            Target::Back => Command::Back,
            // A slot not read yet would look empty, and a save over it would not ask.
            Target::Slot(_) if self.stale => return (None, None),
            Target::Slot(index) => {
                let slot = self.slot(index);
                let state = self.slots.get(index as usize).unwrap_or(&State::Empty);
                match (self.mode, state) {
                    (Mode::Save, State::Empty) => Command::Save(slot),
                    (Mode::Save, _) => Command::AskOverwrite(slot),
                    (Mode::Load, State::Filled { .. }) => Command::Load(slot),
                    (Mode::Load, State::Unreadable(_) | State::Newer(_)) => {
                        Command::TellUnreadable(slot)
                    }
                    (Mode::Load, State::Empty) => return (Some(SystemSe::Cancel), None),
                }
            }
        };
        if let Target::Slot(_) = picked {
            self.buttons.set(time, Some(picked), self.buttons.over());
            self.refocus(time);
        }
        self.picked = Some((command, time));
        (None, None)
    }

    #[must_use]
    pub fn pulse(&self, time: Micros) -> f32 {
        let Some((left, from)) = self.away else {
            return self.pulsing(time);
        };
        Tween {
            start: left,
            duration: AWAY,
            from,
            to: 1.0,
            ease: Ease::OutExpo,
        }
        .at(time)
        .min(1.0)
    }

    fn pulsing(&self, time: Micros) -> f32 {
        let since = time.saturating_sub(self.focused.1) % (2 * PULSE_HALF);
        #[expect(
            clippy::cast_precision_loss,
            reason = "under two seconds of microseconds"
        )]
        let phase = since as f32 / PULSE_HALF as f32;
        0.25f32.mul_add(-(std::f32::consts::PI * phase).cos(), 0.75)
    }

    /// The cursor eases to 1 and holds while a box is open, as on the PC.
    pub fn leave(&mut self, time: Micros) {
        if self.away.is_none() {
            self.away = Some((time, self.pulsing(time)));
        }
    }

    /// The pulse restarts on its falling half, as on the PC.
    pub const fn come_back(&mut self, time: Micros) {
        if self.away.take().is_none() {
            return;
        }
        self.focused.1 = time.saturating_sub(PULSE_HALF);
    }

    #[must_use]
    pub fn hover(&self, target: Target, time: Micros) -> f32 {
        if self.buttons.over() != Some(target) {
            return 0.0;
        }
        let (_, since) = self.buttons.state(target, time, true);
        Tween {
            start: time - since,
            duration: HOVER,
            from: 0.0,
            to: 1.0,
            ease: Ease::OutExpo,
        }
        .at(time)
        .min(1.0)
    }

    #[must_use]
    pub fn slide(&self, time: Micros) -> f32 {
        self.slide.map_or(0.0, |(start, side)| {
            Tween {
                start,
                duration: SLIDE,
                from: side * SLIDE_FROM,
                to: 0.0,
                ease: Ease::OutExpo,
            }
            .at(time)
        })
    }

    #[must_use]
    pub fn load_black(&self, time: Micros) -> f32 {
        match self.picked {
            Some((Command::Load(_), at)) => linear(at, LOAD_BLACK, time),
            _ => 0.0,
        }
    }

    /// Every pick but a load is done at once: the caller's mask closes the screen.
    #[must_use]
    pub const fn done(&self, time: Micros) -> bool {
        match self.picked {
            None => false,
            Some((Command::Load(_), at)) => time >= at + LOAD_BLACK,
            Some(_) => true,
        }
    }
}

impl FileScreen {
    pub fn free(&mut self, pictures: &mut impl Pictures) {
        let shown = self.thumbnails.drain(..).map(|thumbnail| thumbnail.upload);
        for upload in shown.chain(self.leaving.drain(..)) {
            pictures.free(upload);
        }
    }

    fn state(&self, id: &str, time: Micros) -> (&'static str, f32) {
        let tab = match self.mode {
            Mode::Save => "save_chk",
            Mode::Load => "load_chk",
        };
        if id == tab || page_of(id) == Some(self.page) {
            return ("on", 0.0);
        }
        let target = match id {
            "pageprev_btn" => Target::Prev,
            "pagenext_btn" => Target::Next,
            "back_btn" => Target::Back,
            _ => return ("off", 0.0),
        };
        let (name, since) = self.buttons.state(target, time, true);
        #[expect(
            clippy::cast_precision_loss,
            reason = "an animate's seconds, far below 2^24 us"
        )]
        let seconds = since as f32 / 1_000_000.0;
        (name, seconds)
    }

    pub fn draw(
        &mut self,
        frame: u64,
        time: Micros,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> Vec<Layer> {
        let mut failed = Vec::new();
        match self.load(pictures) {
            Ok(true) => {}
            Ok(false) => return Vec::new(),
            Err(error) => {
                failed.push(error);
            }
        }
        self.poll_thumbnails(pictures);
        failed.extend(
            self.thumbnails
                .iter()
                .filter_map(|thumbnail| thumbnail.made.as_ref()?.as_ref().err().cloned()),
        );
        self.poll(time, usize::MAX, pictures, &mut failed);
        let layers = if self.awaits_thumbnails() {
            self.slide = self.slide.map(|(_, side)| (time, side));
            self.drawn.clone()
        } else {
            self.page_at(time)
        };
        for error in failed {
            if !self.reported.contains(&error) {
                missing.push((frame, format!("file screen: {error}")));
                self.reported.push(error);
            }
        }
        self.drawn.clone_from(&layers);
        layers
    }

    /// `time` is inside the last drawn frame. The PC samples its tweens at its own frame times.
    #[must_use]
    pub fn layers_at(&self, time: Micros) -> Vec<Layer> {
        if self.drawn.is_empty() || self.awaits_thumbnails() {
            return self.drawn.clone();
        }
        self.page_at(time)
    }

    fn page_at(&self, time: Micros) -> Vec<Layer> {
        let mut layers = self.dialog.as_ref().map_or_else(Vec::new, |dialog| {
            let (mut layers, buttons) = self.layers(dialog, time);
            layers.extend(self.cursors(dialog, time));
            layers.extend(buttons);
            layers
        });
        let texts = self.texts(time);
        if !texts.is_empty() {
            layers.push(crate::text_layer(Content::Labels(texts)));
        }
        let black = self.load_black(time);
        if black > 0.0 {
            layers.push(fill(DISPLAY, [0, 0, 0, 255], black));
        }
        layers
    }

    fn hrefs(&self, time: Micros) -> Vec<String> {
        let Some(dialog) = &self.dialog else {
            return Vec::new();
        };
        let placed = dialog.resolve(|id| self.state(id, time));
        let mut hrefs: Vec<String> = placed
            .iter()
            .filter_map(|each| {
                let Paint::Picture(href) = each.paint else {
                    return None;
                };
                let tab = href.contains("page_quick") || href.contains("page_auto");
                (href != CURSOR && !(tab && self.mode == Mode::Save)).then(|| href.to_owned())
            })
            .collect();
        hrefs.push(self.header().to_owned());
        hrefs.push(format!("./{}.png", self.slot_picture()));
        let newest_shown = (0..PER_PAGE).any(|index| {
            matches!(self.slots.get(index as usize), Some(State::Filled { .. }))
                && self.newest == Some(self.slot(index))
        });
        if newest_shown {
            hrefs.push("./new.png".to_owned());
        }
        hrefs.push(CURSOR.to_owned());
        hrefs
    }

    const fn header(&self) -> &'static str {
        match self.mode {
            Mode::Save => "./save_text.png",
            Mode::Load => "./load_text.png",
        }
    }

    const fn slot_picture(&self) -> &'static str {
        match self.mode {
            Mode::Save => "save_0",
            Mode::Load => "load_0",
        }
    }

    fn found(&self, href: &str) -> Option<Layer> {
        self.resident
            .iter()
            .find(|(each, _)| each == href)
            .map(|(_, found)| found.clone())
    }

    #[must_use]
    pub fn drawn(&self) -> &[Layer] {
        &self.drawn
    }

    /// Every loaded picture, drawn or not. The screen does not ask for one twice, so the platform must keep them
    /// resident.
    pub fn held(&self) -> impl Iterator<Item = &Layer> {
        self.resident.iter().map(|(_, layer)| layer)
    }

    fn covers(&self, index: u32) -> bool {
        self.covered.get(index as usize) == Some(&true)
    }

    fn awaits_thumbnails(&self) -> bool {
        self.thumbnails
            .iter()
            .any(|thumbnail| thumbnail.made.is_none())
    }

    fn poll_thumbnails(&mut self, pictures: &mut impl Pictures) {
        for thumbnail in &mut self.thumbnails {
            if thumbnail.made.is_none() {
                thumbnail.made = pictures.uploaded(thumbnail.upload).transpose();
            }
        }
        if !self.awaits_thumbnails() {
            for upload in self.leaving.drain(..) {
                pictures.free(upload);
            }
        }
    }

    fn upload_thumbnails(&mut self, pictures: &mut impl Pictures) {
        for (index, state) in (0..PER_PAGE).zip(&self.slots) {
            let State::Filled { head, .. } = state else {
                continue;
            };
            if self.covers(index) || self.thumbnails.iter().any(|each| each.index == index) {
                continue;
            }
            let upload = pictures.upload(
                u32::from(THUMB_WIDTH),
                u32::from(THUMB_HEIGHT),
                &head.thumbnail.0,
            );
            self.thumbnails.push(Thumbnail {
                index,
                upload,
                made: None,
            });
        }
    }

    /// The page, then what draws over the cursors.
    fn layers(&self, dialog: &Dialog, time: Micros) -> (Vec<Layer>, Vec<Layer>) {
        let placed = dialog.resolve(|id| self.state(id, time));
        let template = |id: &str| dialog.rect(id).unwrap_or_default();
        let slot_picture = self.slot_picture();
        let picture = |href: &str| self.found(href);
        let mut layers = vec![fill(DISPLAY, [0, 0, 0, 255], 1.0)];
        let mut buttons = Vec::new();
        for each in &placed {
            let Paint::Picture(href) = each.paint else {
                continue;
            };
            // The PC's Save screen draws neither tab.
            let tab = href.contains("page_quick") || href.contains("page_auto");
            if href == CURSOR || (tab && self.mode == Mode::Save) {
                continue;
            }
            if let Some(found) = picture(href) {
                let drawn = layer(each, each.rect, Tween::constant(each.opacity), found);
                if href == FRAME {
                    layers.push(drawn);
                } else {
                    buttons.push(drawn);
                }
            }
        }
        let header = self.header();
        if let Some(found) = picture(header) {
            let id = header.trim_start_matches("./").trim_end_matches(".png");
            let rect = template(id);
            layers.push(layer(
                &plain(rect, false),
                rect,
                Tween::constant(1.0),
                found,
            ));
        }
        let base = template(slot_picture);
        let base = [base[0], base[1], base[2] - base[0], base[3] - base[1]];
        let [item_x, item_y, ..] = template("item_base");
        let slide = self.slide(time);
        for index in 0..PER_PAGE {
            let [dx, dy] = Self::slot_offset(index);
            let offset = [dx + slide, dy];
            if let Some(found) = picture(&format!("./{slot_picture}.png")) {
                let rect = place([item_x, item_y, item_x + base[2], item_y + base[3]], offset);
                layers.push(layer(
                    &plain(rect, false),
                    rect,
                    Tween::constant(1.0),
                    found,
                ));
            }
            let filled = matches!(self.slots.get(index as usize), Some(State::Filled { .. }));
            let made = self.thumbnails.iter().find(|each| each.index == index);
            if let Some(Ok(texture)) = made.and_then(|thumbnail| thumbnail.made.as_ref()) {
                let [left, top, right, bottom] = place(template("item_thumbnl"), offset);
                layers.push(thumbnail(*texture, [left, top, right, bottom]));
            } else if self.covers(index) {
                let [left, top, right, bottom] = place(template("item_thumbnl"), offset);
                let [left, top] = to_display([left, top]);
                let [right, bottom] = to_display([right, bottom]);
                layers.push(fill([left, top, right, bottom], [0, 0, 0, 255], 1.0));
            }
            let newest = self.newest == Some(self.slot(index));
            if filled
                && newest
                && let Some(found) = picture("./new.png")
            {
                let rect = place(template("new"), offset);
                layers.push(layer(
                    &plain(rect, false),
                    rect,
                    Tween::constant(1.0),
                    found,
                ));
            }
        }
        (layers, buttons)
    }

    /// No cursor shows while a page slides. Its pulse goes on unseen.
    fn cursors(&self, dialog: &Dialog, time: Micros) -> Vec<Layer> {
        if self.slide.is_some_and(|(start, _)| time < start + SLIDE) {
            return Vec::new();
        }
        let over = self.buttons.over();
        [
            (Some(Target::Slot(self.focus())), self.pulse(time)),
            (over, over.map_or(0.0, |over| self.hover(over, time))),
        ]
        .into_iter()
        .filter_map(|(target, cursor)| {
            let Some(Target::Slot(index)) = target else {
                return None;
            };
            let found = self.found(CURSOR)?;
            let [dx, dy] = Self::slot_offset(index);
            let rect = place(dialog.rect(HIT)?, [dx + self.slide(time), dy]);
            Some(layer(
                &plain(rect, true),
                rect,
                Tween::constant(cursor),
                found,
            ))
        })
        .collect()
    }

    #[must_use]
    pub fn texts(&self, time: Micros) -> Vec<Label> {
        let Some(dialog) = &self.dialog else {
            return Vec::new();
        };
        // A shift keeps the text's box, so its glyphs are laid out once a page and not on every frame of the slide.
        let slide = self.slide(time);
        let label = |id: &str, index: u32, text: String, size: u32| {
            let [left, top, right, bottom] = dialog.rect(id)?;
            let [dx, dy] = Self::slot_offset(index);
            let [left, top] = to_display([left + dx, top + dy]);
            let [right, bottom] = to_display([right + dx, bottom + dy]);
            Some(Label {
                text,
                size,
                rect: [left, top, right, bottom],
                shift: [slide * SCALE, 0.0],
                slant: 0.0,
                colour: [1.0; 4],
                opacity: 1.0,
                centred: false,
                caret: None,
            })
        };
        (0..PER_PAGE)
            .flat_map(|index| {
                let (second, comment) = match self.slots.get(index as usize) {
                    Some(State::Filled { time, head }) => (
                        label("item_date", index, date(*time), DATE_SIZE),
                        Some(&head.comment)
                            .filter(|comment| !comment.is_empty())
                            .and_then(|comment| {
                                label("item_comment", index, comment.clone(), COMMENT_SIZE)
                            }),
                    ),
                    Some(State::Unreadable(_) | State::Newer(_)) => (
                        label("item_comment", index, UNREADABLE.to_owned(), DATE_SIZE),
                        None,
                    ),
                    _ => (None, None),
                };
                [
                    label("item_num", index, number_text(self.slot(index)), NUM_SIZE),
                    second,
                    comment,
                ]
            })
            .flatten()
            .collect()
    }
}

fn number_text(slot: Slot) -> String {
    let number = slot.number;
    match slot.kind {
        Kind::Quick => format!("Quick No.{number}"),
        Kind::Auto => format!("Auto No.{number}"),
        Kind::Save => format!("No.{number}"),
    }
}

fn page_of(id: &str) -> Option<u32> {
    let name = id.strip_prefix("page_")?.strip_suffix("_opt")?;
    match name {
        "quick" => Some(QUICK_PAGE),
        "auto" => Some(AUTO_PAGE),
        _ => name
            .parse::<u32>()
            .ok()
            .filter(|page| (1..=PAGES).contains(page))
            .map(|page| page - 1),
    }
}

const DISPLAY: [f32; 4] = [0.0, 0.0, 960.0, 544.0];

fn picture(
    pictures: &mut impl Pictures,
    dialog: &Dialog,
    href: &str,
    failed: &mut Vec<String>,
) -> Option<Layer> {
    pictures
        .screen_picture(&dialog.picture(href))
        .unwrap_or_else(|error| {
            failed.push(error);
            None
        })
}

const fn place([left, top, right, bottom]: [f32; 4], [dx, dy]: [f32; 2]) -> [f32; 4] {
    [left + dx, top + dy, right + dx, bottom + dy]
}

const fn plain(rect: [f32; 4], add: bool) -> Placed<'static> {
    Placed {
        paint: Paint::Fill([0; 4]),
        rect,
        opacity: 1.0,
        add,
        button: None,
    }
}

#[must_use]
pub const fn fill(rect: [f32; 4], colour: [u8; 4], alpha: f32) -> Layer {
    Layer {
        content: Content::Fill { colour, rect },
        scale: [1.0, 1.0],
        turn: 0.0,
        offset: [0.0, 0.0],
        opacity: Tween::constant(alpha),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    }
}

fn thumbnail(texture: TextureId, [left, top, right, bottom]: [f32; 4]) -> Layer {
    let shown = [u32::from(THUMB_WIDTH), u32::from(THUMB_HEIGHT)];
    Layer {
        content: Content::Picture(vec![Tile {
            texture,
            x: 0,
            y: 0,
            width: shown[0].next_power_of_two(),
            height: shown[1].next_power_of_two(),
            shown,
            border: 0,
        }]),
        scale: [
            (right - left) * SCALE / f32::from(THUMB_WIDTH),
            (bottom - top) * SCALE / f32::from(THUMB_HEIGHT),
        ],
        turn: 0.0,
        offset: [left * SCALE, top.mul_add(SCALE, TOP)],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    }
}

/// `time` is in seconds since the epoch, in the player's local time.
fn date(time: u64) -> String {
    let days = time / 86_400;
    let seconds = time % 86_400;
    // Howard Hinnant's days-to-civil, for days since 1970-01-01.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{month:02}/{day:02}/{year:04} {:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60
    )
}

fn linear(start: Micros, duration: Micros, time: Micros) -> f32 {
    Tween {
        start,
        duration,
        from: 0.0,
        to: 1.0,
        ease: Ease::Linear,
    }
    .at(time)
}

#[cfg(test)]
mod tests {
    use saves::slot::{Head, Thumbnail};

    use super::*;

    const FILE_SVG: &str = "<svg width='640px' height='360px'><g transform='scale(0.8)'>
        <g id='list_base'><image id='hit' x='124' y='172' width='508' height='148' xlink:href='./cursor.png'/></g>
        <defs><image id='save_0' x='124' y='496' width='512' height='156' xlink:href='./save_0.png'/>
        <image id='save_text' x='0' y='96' width='1224' height='48' xlink:href='./save_text.png'/>
        <rect id='item_base' x='124' y='171' width='510' height='153' fill=''/>
        <rect id='item_thumbnl' x='143' y='190' width='197' height='111' fill=''/>
        <rect id='item_num' x='355' y='186' width='264' height='27' fill=''/>
        <rect id='item_comment' x='355' y='243' width='264' height='63' fill=''/>
        <rect id='item_date' x='355' y='217' width='264' height='18' fill=''/>
        <image id='new' x='136' y='180' width='40' height='16' xlink:href='./new.png'/></defs>
        <ui:button tabstop='' id='pagenext_btn' x='1214' y='380' width='42' height='62' off='#n'/>
        <ui:button tabstop='' id='pageprev_btn' x='25' y='380' width='42' height='62' off='#p'/>
        <ui:button tabstop='' id='back_btn' x='944' y='673' width='284' height='47' off='#b'/>
        <image id='q' x='4' y='673' width='214' height='47' xlink:href='./page_quick_c.png'/>
        <ui:button id='page_quick_opt' tabstop='' x='4' y='673' width='214' height='47' on='#q'/>
        <ui:button id='page_auto_opt' tabstop='' x='224' y='673' width='214' height='47' on='#a'/>
        <ui:button id='save_chk' x='349' y='0' width='290' height='80'/>
        </g></svg>";

    #[derive(Default)]
    struct Svg {
        uploads: u32,
        making: bool,
        freed: Vec<Upload>,
    }

    impl Pictures for Svg {
        fn screen_picture(&mut self, _path: &str) -> Result<Option<scene::Layer>, String> {
            Ok(Some(fill([0.0, 0.0, 1.0, 1.0], [255; 4], 1.0)))
        }

        fn upload(&mut self, width: u32, height: u32, rgba: &[u8]) -> Upload {
            assert_eq!(rgba.len(), (width * height * 4) as usize);
            self.uploads += 1;
            Upload(100 + self.uploads)
        }

        fn uploaded(&mut self, upload: Upload) -> Result<Option<TextureId>, String> {
            Ok((!self.making).then_some(TextureId(upload.0)))
        }

        fn free(&mut self, upload: Upload) {
            self.freed.push(upload);
        }

        fn picture(&mut self, name: &str) -> Result<Option<scene::Layer>, String> {
            Err(format!("no picture {name}"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(format!("no mask {name}")))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            assert_eq!(path, SVG);
            Ok(Some(FILE_SVG.to_owned()))
        }
    }

    fn px_centre(x: f32, y: f32, width: f32, height: f32) -> (f32, f32) {
        to_display([(x + width / 2.0) * 0.8, (y + height / 2.0) * 0.8]).into()
    }

    fn filled() -> State {
        State::Filled {
            head: Head {
                comment: String::new(),
                label: 0,
                thumbnail: Thumbnail(vec![
                    0;
                    usize::from(THUMB_WIDTH) * usize::from(THUMB_HEIGHT) * 4
                ]),
            },
            time: 1,
        }
    }

    fn centre(file: &FileScreen, index: u32) -> (f32, f32) {
        let [left, top, right, bottom] = file.slot_box(index).unwrap();
        (f32::midpoint(left, right), f32::midpoint(top, bottom))
    }

    fn screen(mode: Mode) -> FileScreen {
        shown(mode, &mut Svg::default(), Vec::new())
    }

    fn shown(mode: Mode, pictures: &mut Svg, covered: Vec<bool>) -> FileScreen {
        let mut screen = FileScreen::new(mode, 0);
        assert!(screen.load(pictures).unwrap());
        screen.covered = covered;
        screen.show(
            0,
            0,
            vec![
                State::Empty,
                filled(),
                State::Unreadable("damaged".to_owned()),
                State::Empty,
                State::Empty,
                State::Empty,
            ],
            pictures,
        );
        screen
    }

    #[test]
    fn save_saves_an_empty_slot_at_once_and_asks_over_a_held_one() {
        for (index, command) in [
            (0, Command::Save(Slot::save(1))),
            (1, Command::AskOverwrite(Slot::save(2))),
            (2, Command::AskOverwrite(Slot::save(3))),
        ] {
            let mut file = screen(Mode::Save);
            let (x, y) = centre(&file, index);
            file.input(10, Input::Tap { x, y });
            assert_eq!(file.picked, Some((command, 10)));
        }
    }

    #[test]
    fn load_loads_a_filled_slot_and_refuses_the_rest() {
        let mut file = screen(Mode::Load);
        let (x, y) = centre(&file, 0);
        assert_eq!(
            file.input(1, Input::Tap { x, y }),
            (Some(SystemSe::Cancel), None)
        );
        assert_eq!(file.picked, None);
        file.input(2, Input::Forward);
        file.input(3, Input::Confirm);
        assert_eq!(file.picked, Some((Command::Load(Slot::save(2)), 3)));
        assert!(!file.done(3 + LOAD_BLACK - 1));
        assert!(file.done(3 + LOAD_BLACK));
    }

    #[test]
    fn the_slots_sit_on_the_pcs_grid() {
        let file = screen(Mode::Save);
        let [left, top, ..] = file.slot_box(3).unwrap();
        let [x, y] = to_display([(124.0 + 522.0) * 0.8, (172.0 + 164.0) * 0.8]);
        assert!(
            (left - x).abs() < 1e-3 && (top - y).abs() < 1e-3,
            "{left},{top}"
        );
        assert_eq!(file.target_at(left + 1.0, top + 1.0), Some(Target::Slot(3)));
    }

    #[test]
    fn the_arrows_turn_the_page_and_stop_at_both_ends() {
        let mut file = screen(Mode::Save);
        let (x, y) = px_centre(25.0, 380.0, 42.0, 62.0);
        assert_eq!(file.input(1, Input::Tap { x, y }).1, None);
        assert_eq!(file.input(1, Input::PagePrev).1, None);
        let (x, y) = px_centre(1214.0, 380.0, 42.0, 62.0);
        assert_eq!(file.input(1, Input::Tap { x, y }).1, Some(1));
        assert_eq!(file.input(1, Input::PageNext).1, Some(1));
        file.show(1, PAGES - 1, Vec::new(), &mut Svg::default());
        assert_eq!(file.input(1, Input::PageNext).1, None);
        file.show(1, 1, Vec::new(), &mut Svg::default());
        assert_eq!(file.input(1, Input::PagePrev).1, Some(0));
        let (x, y) = px_centre(944.0, 673.0, 284.0, 47.0);
        file.input(1, Input::Tap { x, y });
        assert_eq!(file.picked, Some((Command::Back, 1)));
        file.show(2, 7, Vec::new(), &mut Svg::default());
        assert_eq!(FileScreen::page_slots(file.page), (Kind::Save, 43..49));
    }

    #[test]
    fn load_has_the_quick_and_auto_pages_and_save_has_not() {
        let quick = px_centre(4.0, 673.0, 214.0, 47.0);
        let auto = px_centre(224.0, 673.0, 214.0, 47.0);
        let mut save = screen(Mode::Save);
        assert_eq!(save.input(1, Input::PagePrev).1, None);
        assert_eq!(
            save.input(
                1,
                Input::Tap {
                    x: quick.0,
                    y: quick.1
                }
            )
            .1,
            None
        );
        let mut load = screen(Mode::Load);
        assert_eq!(load.input(1, Input::PagePrev).1, None);
        assert_eq!(
            load.input(
                1,
                Input::Tap {
                    x: quick.0,
                    y: quick.1
                }
            )
            .1,
            Some(QUICK_PAGE)
        );
        assert_eq!(
            load.input(
                1,
                Input::Tap {
                    x: auto.0,
                    y: auto.1
                }
            )
            .1,
            Some(AUTO_PAGE)
        );
        load.show(
            2,
            AUTO_PAGE,
            vec![State::Empty, filled()],
            &mut Svg::default(),
        );
        assert_eq!(load.input(3, Input::PageNext).1, None);
        load.input(3, Input::Forward);
        load.input(4, Input::Confirm);
        let auto_2 = Slot {
            kind: Kind::Auto,
            number: 2,
        };
        assert_eq!(load.picked, Some((Command::Load(auto_2), 4)));
        assert_eq!(FileScreen::page_slots(QUICK_PAGE), (Kind::Quick, 1..7));
    }

    #[test]
    fn the_save_tab_takes_no_click_over_the_title() {
        let tab = px_centre(349.0, 0.0, 290.0, 80.0);
        let tap = Input::Tap { x: tab.0, y: tab.1 };
        let mut title = screen(Mode::Load);
        title.can_save = false;
        assert_eq!(title.input(1, tap), (None, None));
        assert_eq!(title.mode, Mode::Load);
        let mut story = screen(Mode::Load);
        assert_eq!(story.input(1, tap), (None, Some(0)));
        assert_eq!(story.mode, Mode::Save);
    }

    #[test]
    fn the_focus_pulses_as_the_pcs() {
        let file = screen(Mode::Save);
        assert!((file.pulse(172_000) - 0.536).abs() < 0.002);
        assert!((file.pulse(439_000) - 0.7024).abs() < 0.002);
        assert!((file.pulse(1_000_000) - 1.0).abs() < 1e-4);
        assert!((file.pulse(2_000_000) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn the_loads_black_is_linear_as_the_pcs() {
        let mut file = screen(Mode::Load);
        file.picked = Some((Command::Load(Slot::save(2)), 0));
        for (ms, alpha) in [
            (68, 0.134),
            (152, 0.302),
            (242, 0.482),
            (440, 0.878),
            (603, 1.0),
        ] {
            assert!(
                (file.load_black(ms * 1000) - alpha).abs() < 0.005,
                "{ms} ms"
            );
        }
    }

    #[test]
    fn back_hands_the_close_to_the_callers_mask() {
        let mut file = screen(Mode::Save);
        file.input(500_000, Input::Cancel);
        assert_eq!(file.picked, Some((Command::Back, 500_000)));
        assert!(file.done(500_000));
    }

    #[test]
    fn the_page_draws_over_an_opaque_base_with_its_thumbnail_and_cursor() {
        let mut pictures = Svg::default();
        let mut file = shown(Mode::Save, &mut pictures, Vec::new());
        let time = 172_000;
        let layers = file.draw(0, time, &mut pictures, &mut Vec::new());
        assert!(matches!(
            layers[0].content,
            Content::Fill {
                colour: [0, 0, 0, 255],
                ..
            }
        ));
        assert_eq!(pictures.uploads, 1);
        let thumbnails: Vec<&Layer> = layers
            .iter()
            .filter(|layer| {
                matches!(&layer.content, Content::Picture(tiles) if tiles[0].texture == TextureId(101))
            })
            .collect();
        assert_eq!(thumbnails.len(), 1);
        let [x, y] = to_display([(143.0 + 522.0) * 0.8, 190.0 * 0.8]);
        assert!((thumbnails[0].offset[0] - x).abs() < 1e-3);
        assert!((thumbnails[0].offset[1] - y).abs() < 1e-3);
        let cursor = layers
            .iter()
            .rfind(|layer| layer.blend == Blend::Screen)
            .unwrap();
        let want = file.pulse(time);
        assert!((cursor.opacity.at(time) - want).abs() < 1e-5);
        file.draw(1, time, &mut pictures, &mut Vec::new());
        assert_eq!(pictures.uploads, 1, "a thumbnail uploads once a page");
        file.show(time, 1, Vec::new(), &mut pictures);
        assert_eq!(pictures.freed, [Upload(101)]);
    }

    #[test]
    fn a_page_shows_once_its_thumbnails_are_made() {
        let mut pictures = Svg::default();
        let mut file = shown(Mode::Save, &mut pictures, Vec::new());
        let draw = |file: &mut FileScreen, time, pictures: &mut Svg| {
            format!("{:?}", file.draw(0, time, pictures, &mut Vec::new()))
        };
        let old = draw(&mut file, 172_000, &mut pictures);
        pictures.making = true;
        file.turn = Some(1.0);
        let slots = file.slots.clone();
        file.show(200_000, 1, slots, &mut pictures);
        assert_eq!(draw(&mut file, 233_000, &mut pictures), old);
        assert_eq!(draw(&mut file, 266_000, &mut pictures), old);
        assert_eq!(format!("{:?}", file.layers_at(270_000)), old);
        assert_eq!(pictures.freed, []);
        pictures.making = false;
        let new = draw(&mut file, 300_000, &mut pictures);
        assert!(new.contains("TextureId(102)") && !new.contains("TextureId(101)"));
        assert!((file.slide(266_000) - SLIDE_FROM).abs() < 1e-3);
        assert_eq!(pictures.freed, [Upload(101)]);
        assert_eq!(pictures.uploads, 2);
    }

    #[test]
    fn a_covered_slot_shows_black_for_its_thumbnail() {
        let mut pictures = Svg::default();
        let mut file = shown(Mode::Load, &mut pictures, vec![false, true]);
        let slots = file.slots.clone();
        let layers = file.draw(0, 172_000, &mut pictures, &mut Vec::new());
        assert_eq!(pictures.uploads, 0);
        let [x, y] = to_display([(143.0 + 522.0) * 0.8, 190.0 * 0.8]);
        assert!(layers.iter().any(|layer| matches!(
            layer.content,
            Content::Fill { colour: [0, 0, 0, 255], rect: [left, top, ..] }
                if (left - x).abs() < 1e-3 && (top - y).abs() < 1e-3
        )));
        assert_eq!(file.slots, slots);
    }

    #[test]
    fn the_cursor_hides_through_a_page_slide_and_its_pulse_goes_on() {
        let mut file = screen(Mode::Load);
        let mut pictures = Svg::default();
        let cursors = |file: &mut FileScreen, pictures: &mut Svg, time| -> Vec<f32> {
            file.draw(0, time, pictures, &mut Vec::new())
                .iter()
                .filter(|layer| layer.blend == Blend::Screen)
                .map(|layer| layer.opacity.at(time))
                .collect()
        };
        assert_eq!(cursors(&mut file, &mut pictures, 300_000).len(), 1);
        let (_, page) = file.input(400_000, Input::PageNext);
        file.show(400_000, page.unwrap(), Vec::new(), &mut pictures);
        assert_eq!(
            cursors(&mut file, &mut pictures, 400_000),
            Vec::<f32>::new()
        );
        assert_eq!(
            cursors(&mut file, &mut pictures, 899_000),
            Vec::<f32>::new()
        );
        let back = cursors(&mut file, &mut pictures, 1_000_000);
        assert_eq!(back.len(), 1);
        assert!((back[0] - file.pulse(1_000_000)).abs() < 1e-5);
        assert!(
            (file.pulse(1_000_000) - file.pulse(3_000_000)).abs() < 1e-5,
            "one 2 s cycle"
        );
        assert!(
            file.pulse(1_000_000) > 0.99,
            "in phase from the open: its top"
        );
    }

    #[test]
    fn load_draws_the_lit_quick_tab_and_save_no_tab() {
        let drawn = |mode, page| {
            let mut file = screen(mode);
            let mut pictures = Svg::default();
            file.show(0, page, Vec::new(), &mut pictures);
            file.draw(0, 0, &mut pictures, &mut Vec::new()).len()
        };
        assert_eq!(drawn(Mode::Load, QUICK_PAGE), drawn(Mode::Save, 0) + 1);
    }

    #[test]
    fn a_page_turn_slides_the_new_page_in_and_a_tab_does_not() {
        let mut file = screen(Mode::Load);
        let mut pictures = Svg::default();
        let (_, page) = file.input(0, Input::PageNext);
        file.show(1_000, page.unwrap(), Vec::new(), &mut pictures);
        let pc_px = |time: Micros| file.slide(time) * 1280.0 / 1024.0;
        assert!((pc_px(1_000) - 1280.0).abs() < 1e-3);
        assert!((pc_px(216_000) - 64.0).abs() < 1.0, "{}", pc_px(216_000));
        assert!((pc_px(377_000) - 6.0).abs() < 1.0, "{}", pc_px(377_000));
        assert!(file.slide(501_000).abs() < f32::EPSILON);
        let number = |file: &FileScreen, time| file.texts(time)[0].clone();
        let (sliding, still) = (number(&file, 216_000), number(&file, 501_000));
        assert_eq!(
            sliding.rect, still.rect,
            "laid out once for the whole slide"
        );
        let shift = sliding.shift[0] - still.shift[0];
        assert!(file.slide(216_000).mul_add(-SCALE, shift).abs() < 1e-3);
        let (_, page) = file.input(600_000, Input::PagePrev);
        file.show(600_000, page.unwrap(), Vec::new(), &mut pictures);
        assert!(
            (file.slide(600_000) + 1024.0).abs() < 1e-3,
            "prev enters from the left"
        );
        let (_, page) = file.input(1_200_000, Input::PageNext);
        file.show(1_200_000, page.unwrap(), Vec::new(), &mut pictures);
        file.can_save = true;
        let [x, y] = to_display([400.0 * 0.8, 40.0 * 0.8]);
        let (_, page) = file.input(1_300_000, Input::Tap { x, y });
        assert_eq!(page, Some(1), "the Save tab keeps the page shown");
        file.show(1_300_000, 1, Vec::new(), &mut pictures);
        assert!(file.slide(1_300_000).abs() < f32::EPSILON);
    }

    #[test]
    fn a_click_inside_a_slide_turns_again_from_a_whole_width() {
        let mut file = screen(Mode::Load);
        let mut pictures = Svg::default();
        let (_, page) = file.input(0, Input::PageNext);
        file.show(0, page.unwrap(), Vec::new(), &mut pictures);
        assert!(file.slide(155_000) > 0.0, "the first slide still runs");
        let (_, page) = file.input(155_000, Input::PageNext);
        assert_eq!(page, Some(2), "taken");
        file.show(155_000, 2, Vec::new(), &mut pictures);
        assert!(
            (file.slide(155_000) - SLIDE_FROM).abs() < 1e-3,
            "from a whole width"
        );
    }

    #[test]
    fn the_slots_say_their_number_and_date() {
        let mut file = screen(Mode::Load);
        if let Some(State::Filled { head, .. }) = file.slots.get_mut(1) {
            head.comment = "ab12".to_owned();
        }
        let texts = file.texts(0);
        let said: Vec<&str> = texts.iter().map(|label| label.text.as_str()).collect();
        assert_eq!(said.len(), 9);
        assert_eq!(said[..4], ["No.1", "No.2", "01/01/1970 00:00", "ab12"]);
        assert_eq!(said[5], UNREADABLE);
        assert_eq!(texts[3].size, COMMENT_SIZE);
        assert_eq!(date(1_766_403_000), "12/22/2025 11:30");
    }

    #[test]
    fn a_box_over_the_slots_eases_the_cursor_to_1_and_holds() {
        let pulse = |file: &FileScreen, time| (file.pulse(time) * 255.0).round();
        let mut falling = screen(Mode::Save);
        assert_eq!(pulse(&falling, 1_833_500), 136.0);
        falling.leave(1_833_500);
        assert_eq!(
            pulse(&falling, 1_980_500),
            212.0,
            "it rises in a falling half"
        );
        assert_eq!(pulse(&falling, 2_900_000), 255.0);
        assert_eq!(pulse(&falling, 9_000_000), 255.0, "held, no fall");
        falling.come_back(10_927_000);
        assert_eq!(pulse(&falling, 11_602_000), 158.0);

        let mut rising = screen(Mode::Save);
        rising.leave(2_800_000);
        assert_eq!(pulse(&rising, 2_831_000), 245.0, "the rise goes on");
        assert_eq!(pulse(&rising, 10_900_000), 255.0);
    }

    #[test]
    fn the_hover_eases_in_as_the_pcs_and_plays_nothing() {
        let mut file = screen(Mode::Save);
        let (x, y) = centre(&file, 0);
        assert_eq!(file.input(0, Input::Hover { x, y }), (None, None));
        assert!((file.hover(Target::Slot(0), 29_000) - 0.4888).abs() < 0.002);
        assert_eq!(file.hover(Target::Slot(1), 29_000), 0.0);
        let before = file.pulse(700_000);
        file.input(600_000, Input::Hover { x: 1.0, y: 1.0 });
        assert!(
            (file.pulse(700_000) - before).abs() < 1e-6,
            "the pointer leaving or entering the focused slot keeps its pulse"
        );
    }
}
#[cfg(test)]
mod glyph_boxes {
    use super::*;

    struct NoRenderer;

    impl gfx::Renderer for NoRenderer {
        type Error = ();

        fn upload(&mut self, _: u32, _: u32, _: &[u8]) -> Result<TextureId, ()> {
            Ok(TextureId(0))
        }

        fn update(&mut self, _: TextureId, _: &[u8]) -> Result<(), ()> {
            Ok(())
        }

        fn write(
            &mut self,
            _: gfx::TextureId,
            _: [u32; 2],
            _: [u32; 2],
            _: &[u8],
        ) -> Result<(), ()> {
            Ok(())
        }

        fn bake_ahead(&mut self, _: gfx::TextureId, _: gfx::Filter) -> Result<(), ()> {
            Ok(())
        }

        fn submit(&mut self, _: &gfx::DrawList) -> Result<(), ()> {
            Ok(())
        }

        fn read_frame(&mut self) -> Result<Vec<u8>, ()> {
            Ok(Vec::new())
        }
    }

    /// Needs the game's font: `MARIE_GLYPH_FONT` names its `.otf`. Skips when unset.
    #[test]
    fn the_slot_texts_stand_on_the_pcs_glyph_boxes() {
        let Some(boxes) = glyph_boxes(&[
            ("No.1", NUM_SIZE, [231.0, 15.0, 264.0, 27.0]),
            ("12/22/2026 15:02", DATE_SIZE, [231.0, 46.0, 264.0, 18.0]),
        ]) else {
            return;
        };
        assert_eq!(
            boxes,
            [
                [232.0, 30.0, 247.0, 51.0],
                [250.0, 36.0, 265.0, 52.0],
                [267.0, 46.0, 271.0, 51.0],
                [277.0, 30.0, 284.0, 51.0],
                [233.0, 56.0, 238.0, 70.0],
                [244.0, 55.0, 254.0, 70.0],
                [254.0, 54.0, 262.0, 72.0],
                [263.0, 55.0, 273.0, 70.0],
                [275.0, 55.0, 285.0, 70.0],
                [285.0, 54.0, 293.0, 72.0],
                [294.0, 55.0, 304.0, 70.0],
                [305.0, 55.0, 316.0, 71.0],
                [318.0, 55.0, 328.0, 70.0],
                [329.0, 55.0, 340.0, 71.0],
                [349.0, 56.0, 354.0, 70.0],
                [360.0, 56.0, 370.0, 71.0],
                [372.0, 60.0, 376.0, 70.0],
                [378.0, 55.0, 389.0, 71.0],
                [391.0, 55.0, 401.0, 70.0],
            ]
        );
    }

    #[test]
    fn the_quick_slot_label_stands_on_the_pcs_glyph_boxes() {
        let quick = number_text(Slot {
            kind: Kind::Quick,
            number: 1,
        });
        let Some(boxes) = glyph_boxes(&[(&quick, NUM_SIZE, [231.0, 15.0, 264.0, 27.0])]) else {
            return;
        };
        assert_eq!(
            boxes,
            [
                [231.0, 30.0, 250.0, 55.0],
                [252.0, 37.0, 264.0, 52.0],
                [267.0, 32.0, 270.0, 51.0],
                [273.0, 36.0, 287.0, 52.0],
                [288.0, 30.0, 301.0, 51.0],
                [312.0, 30.0, 327.0, 51.0],
                [330.0, 36.0, 345.0, 52.0],
                [347.0, 46.0, 351.0, 51.0],
                [357.0, 30.0, 364.0, 51.0],
            ]
        );
    }

    #[test]
    fn the_auto_slot_label_stands_on_the_pcs_glyph_boxes() {
        let auto = number_text(Slot {
            kind: Kind::Auto,
            number: 1,
        });
        let Some(boxes) = glyph_boxes(&[(&auto, NUM_SIZE, [231.0, 15.0, 264.0, 27.0])]) else {
            return;
        };
        assert_eq!(
            boxes,
            [
                [231.0, 30.0, 250.0, 51.0],
                [251.0, 37.0, 263.0, 52.0],
                [265.0, 32.0, 274.0, 52.0],
                [275.0, 36.0, 290.0, 52.0],
                [301.0, 30.0, 316.0, 51.0],
                [319.0, 36.0, 334.0, 52.0],
                [336.0, 46.0, 340.0, 51.0],
                [346.0, 30.0, 353.0, 51.0],
            ]
        );
    }

    /// The PC draws a `.notdef` box per UTF-16 unit.
    #[test]
    fn a_comment_character_the_font_lacks_draws_a_box_per_utf16_unit() {
        let Some(boxes) =
            glyph_boxes(&[("a\u{1F600}b2", COMMENT_SIZE, [355.0, 243.0, 264.0, 63.0])])
        else {
            return;
        };
        assert_eq!(boxes.len(), 5);
        let size = |[left, top, right, bottom]: [f32; 4]| [right - left, bottom - top];
        assert_eq!(size(boxes[1]), size(boxes[2]));
        let pc = [367.0, 388.0];
        assert!((0..2).all(|unit| (boxes[unit + 1][0] - pc[unit]).abs() <= 1.0));
    }

    #[test]
    fn the_comment_fields_caret_stands_at_the_texts_pen_end() {
        let Some(font) = std::env::var_os("MARIE_GLYPH_FONT") else {
            eprintln!("skipped: set MARIE_GLYPH_FONT to compare the caret with the PC's");
            return;
        };
        let font: std::sync::Arc<[u8]> = std::fs::read(font).expect("the font reads").into();
        let mut labels = scene::text::Labels::new(font, &mut NoRenderer).expect("the font opens");
        let scale = scene::text::DISPLAY_SCALE;
        let field = |text: &str| Label {
            text: text.to_owned(),
            size: 39,
            rect: [330.0, 231.0 - 19.0, 952.0, 273.0].map(|side| side * scale),
            shift: [0.0; 2],
            slant: 0.0,
            colour: [1.0; 4],
            opacity: 1.0,
            centred: false,
            caret: Some(scene::text::Caret {
                top: 231.0 * scale,
                size: [2.0 * scale, 41.0 * scale],
            }),
        };
        for (text, pc) in [("", 330.0), ("ab12", 423.0)] {
            let quads = labels
                .draw(&[&[field(text)]], &mut NoRenderer)
                .expect("the labels lay out");
            let caret = quads[0].last().expect("the caret draws");
            let [top_left, _, _, bottom_right] =
                caret.corners.map(|corner| corner.map(|side| side / scale));
            let [left, top, right, bottom] =
                [top_left[0], top_left[1], bottom_right[0], bottom_right[1]];
            assert!(
                (left - pc).abs() <= 1.0,
                "{text:?}: caret at {left}, the PC's at {pc}"
            );
            assert!((top - 231.0).abs() <= 1.0, "{text:?}: top {top}");
            assert!((right - left - 2.0).abs() < 0.01 && (bottom - top - 41.0).abs() < 0.01);
            // The PC inverts the field under the caret.
            assert_eq!((caret.colour, caret.blend), ([1.0; 4], gfx::Blend::Invert));
        }
    }

    /// In the PC's px. `None` when `MARIE_GLYPH_FONT` is not set.
    fn glyph_boxes(texts: &[(&str, u32, [f32; 4])]) -> Option<Vec<[f32; 4]>> {
        let Some(font) = std::env::var_os("MARIE_GLYPH_FONT") else {
            eprintln!(
                "skipped: set MARIE_GLYPH_FONT to compare the slot texts with the PC's glyph boxes"
            );
            return None;
        };
        let font: std::sync::Arc<[u8]> = std::fs::read(font).expect("the font reads").into();
        let mut labels = scene::text::Labels::new(font, &mut NoRenderer).expect("the font opens");
        let texts: Vec<Label> = texts
            .iter()
            .map(|&(text, size, [left, top, width, height])| Label {
                text: text.to_owned(),
                size,
                rect: [left, top, left + width, top + height]
                    .map(|side| side * scene::text::DISPLAY_SCALE),
                shift: [0.0; 2],
                slant: 0.0,
                colour: [1.0; 4],
                opacity: 1.0,
                centred: false,
                caret: None,
            })
            .collect();
        let quads = labels
            .draw(&[&texts], &mut NoRenderer)
            .expect("the labels lay out");
        // Each glyph's first edge copy sits 1 unit below the glyph's own box.
        Some(
            quads[0]
                .chunks(9)
                .map(|copies| {
                    let [top_left, _, _, bottom_right] = copies[0].corners;
                    [top_left[0], top_left[1], bottom_right[0], bottom_right[1]]
                        .map(|side| side / scene::text::DISPLAY_SCALE)
                        .map(f32::round)
                })
                .map(|[left, top, right, bottom]| [left, top - 1.0, right, bottom - 1.0])
                .collect(),
        )
    }
}
