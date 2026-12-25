//! Config: four tabs and a close button over one page SVG at a time.

use gfx::Blend;
use saves::system::System;
use scene::screen::{Paint, Placed};
use scene::text::Label;
use scene::{Content, Layer, Micros, Tween};

use crate::dialog::{self, Buttons, Dialog, Edit, KnobOver};
use crate::title_screen::layer;
use crate::{Input, Pictures, SystemSe, config};

pub const SVG: &str = "screen/config/config.svg";
pub const CROSSFADE: Micros = 300_000;
const ORIGIN: [f32; 2] = [0.0, 0.0];
const CLOSE: &str = "close_btn";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Game,
    Text,
    Sound,
    Voice,
}

impl Page {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Game, "game"),
        (Self::Text, "text"),
        (Self::Sound, "sound"),
        (Self::Voice, "voice"),
    ];

    fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(page, _)| *page == self)
            .map_or("", |(_, name)| name)
    }

    fn of_tab(id: &str) -> Option<Self> {
        let name = id.strip_prefix("tab_")?.strip_suffix("_opt")?;
        Self::ALL
            .iter()
            .find(|(_, each)| *each == name)
            .map(|(page, _)| *page)
    }

    #[must_use]
    pub fn svg(self) -> String {
        format!("screen/config/{}.svg", self.name())
    }
}

fn option(id: &str) -> Option<(&'static str, &'static str)> {
    let item = id.strip_suffix("_opt")?;
    Some(match item {
        "cheffect_normal" => ("CharaEffectSkip", "FALSE"),
        "cheffect_high" => ("CharaEffectSkip", "TRUE"),
        "cgeffect_normal" => ("CGEffectSkip", "FALSE"),
        "cgeffect_high" => ("CGEffectSkip", "TRUE"),
        "mweffect_normal" => ("EnableShowAnimation", "TRUE"),
        "mweffect_high" => ("EnableShowAnimation", "FALSE"),
        "aspect_16_9" => ("AspectRatio", "16:9"),
        "aspect_4_3" => ("AspectRatio", "4:3"),
        "voicecut_yes" => ("VoiceCut", "TRUE"),
        "voicecut_no" => ("VoiceCut", "FALSE"),
        "savecomment_yes" => ("InputComment", "TRUE"),
        "savecomment_no" => ("InputComment", "FALSE"),
        "autosave_yes" => ("AutoSave", "TRUE"),
        "autosave_no" => ("AutoSave", "FALSE"),
        "openface_yes" => ("OpenFace", "TRUE"),
        "openface_no" => ("OpenFace", "FALSE"),
        "autovoice_yes" => ("IsAutoMSG", "TRUE"),
        "autovoice_no" => ("IsAutoMSG", "FALSE"),
        "skip_readonly" => ("SkipMode", "readonly"),
        "skip_all" => ("SkipMode", "all"),
        "skip_auto" => ("SkipMode", "auto"),
        "skspeed_normal" => ("SkipSpeedHigh", "FALSE"),
        "skspeed_high" => ("SkipSpeedHigh", "TRUE"),
        "readcolor_yes" => ("EnableReadColor", "TRUE"),
        "readcolor_no" => ("EnableReadColor", "FALSE"),
        "fadebgm_yes" => ("FadeBGM", "TRUE"),
        "fadebgm_no" => ("FadeBGM", "FALSE"),
        _ => return None,
    })
}

/// The settings the PC's Config lacks, each a global flag of the script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    Branch,
    /// Off plays the all-ages version of each scene.
    AdultScenes,
}

impl Switch {
    #[must_use]
    pub const fn flag(self) -> &'static str {
        match self {
            Self::Branch => "g_hint",
            Self::AdultScenes => format::splice::ALL_AGES,
        }
    }

    #[must_use]
    pub const fn flag_set(self, on: bool) -> bool {
        match self {
            Self::Branch => on,
            Self::AdultScenes => !on,
        }
    }

    fn of(id: &str) -> Option<(Self, bool)> {
        Some(match id {
            "branch_yes_opt" => (Self::Branch, true),
            "branch_no_opt" => (Self::Branch, false),
            "adult_yes_opt" => (Self::AdultScenes, true),
            "adult_no_opt" => (Self::AdultScenes, false),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switches {
    pub branch: bool,
    pub adult_scenes: bool,
}

impl Default for Switches {
    fn default() -> Self {
        Self {
            branch: false,
            adult_scenes: true,
        }
    }
}

impl Switches {
    const fn on(self, switch: Switch) -> bool {
        match switch {
            Switch::Branch => self.branch,
            Switch::AdultScenes => self.adult_scenes,
        }
    }
}

/// The row's buttons as the game page names them, and as ours.
const BRANCH_OPTIONS: [(&str, &str); 2] = [
    ("screen_window_opt", "branch_yes_opt"),
    ("screen_full_opt", "branch_no_opt"),
];
const BRANCH_LABEL: &str = "Bonus story branch";
/// In the page's units, aligned with the labels beside it.
const BRANCH_LABEL_BOX: [f32; 4] = [74.0, 160.0, 580.0, 209.0];
const LABEL_SIZE: u32 = 28;
const LABEL_SLANT: f32 = 0.2;
const LABELS_PICTURE: &str = "./game_base.png";
const LABELS_AT: [f32; 2] = [0.0, 100.0];
const LABELS_WIDTH: f32 = 1228.0;
const OLD_LABEL_BOX: [f32; 4] = [70.0, 166.0, 300.0, 212.0];

pub(crate) fn with_switches(svg: String) -> String {
    with_adult_switch(with_branch_switch(svg))
}

/// The Window Mode row becomes the extra branch's switch: a Vita has one screen mode.
fn with_branch_switch(mut svg: String) -> String {
    for (old, art, state, [x, y, width], filter) in [
        ("screen_window", "yes", "n", [100, 220, 240], ""),
        ("screen_window", "yes", "c", [100, 220, 240], ""),
        (
            "screen_window",
            "yes",
            "o",
            [96, 216, 244],
            " filter='url(#Add)'",
        ),
        ("screen_full", "no", "n", [352, 220, 244], ""),
        ("screen_full", "no", "c", [352, 220, 244], ""),
        (
            "screen_full",
            "no",
            "o",
            [352, 216, 244],
            " filter='url(#Add)'",
        ),
    ] {
        let head = format!("<image id='{old}_{state}' ");
        let Some(start) = svg.find(&head) else {
            continue;
        };
        let Some(len) = svg[start..].find("/>") else {
            continue;
        };
        let image = format!(
            "{head}x='{x}' y='{y}' width='{width}' height='60' xlink:href='./savecomment_{art}_{state}.png' opacity='1'{filter}"
        );
        svg.replace_range(start..start + len, &image);
    }
    for (old, new) in BRANCH_OPTIONS {
        svg = svg.replace(&format!("id='{old}'"), &format!("id='{new}'"));
    }
    svg
}

const ADULT_LABEL: &str = "18+ scenes";
const ADULT_LABEL_BOX: [f32; 4] = [74.0, 648.0, 340.0, 697.0];
/// The last value is the left edge, clear of the close button at 940.
const ADULT_PILLS: [(&str, &str, u32); 2] = [("adult_yes", "yes", 352), ("adult_no", "no", 604)];
const ADULT_PILLS_TOP: u32 = 648;
/// In the page's units.
const ARROW_BOX: [f32; 4] = [44.0, 172.0, 70.0, 206.0];
const ADULT_ARROW_DOWN: f32 = 488.0;

fn with_adult_switch(mut svg: String) -> String {
    let Some(end) = svg.rfind("</svg>").and_then(|end| svg[..end].rfind("</g>")) else {
        return svg;
    };
    let pills: String = ADULT_PILLS
        .iter()
        .map(|&(id, art, left)| pill(id, art, left, ADULT_PILLS_TOP))
        .collect();
    svg.insert_str(end, &pills);
    svg
}

fn pill(id: &str, art: &str, left: u32, top: u32) -> String {
    let glow_left = if art == "yes" { left - 4 } else { left };
    let width = if art == "yes" { 240 } else { 244 };
    let button_left = if art == "yes" { left } else { left + 3 };
    let glow_top = top - 4;
    let button_top = top + 1;
    let image = |state: &str, x: u32, y: u32, width: u32, filter: &str| {
        format!(
            "<image id='{id}_{state}' x='{x}' y='{y}' width='{width}' height='60' xlink:href='./savecomment_{art}_{state}.png' opacity='1'{filter}/>"
        )
    };
    let states: String = [("check", "c"), ("uncheck", "n")]
        .iter()
        .flat_map(|&(name, picture)| {
            [
                ("normal", ""),
                ("over", "ov"),
                ("focus", "fc"),
                ("focusover", "ov"),
            ]
            .map(|(state, glow)| {
                let glow = if glow.is_empty() {
                    String::new()
                } else {
                    format!("<use xlink:href='#{id}_{glow}'/>")
                };
                format!("<g id='{id}_{name}_{state}'><use xlink:href='#{id}_{picture}'/>{glow}</g>")
            })
        })
        .collect();
    format!(
        "<defs>{}{}{}\
         <g id='{id}_ov'><use xlink:href='#{id}_o'><animate attributeName='opacity' begin='0' dur='0.2' keyTimes='0;1' values='0;1' fill='freeze'/></use></g>\
         <g id='{id}_fc'><use xlink:href='#{id}_o'><animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/></use></g></defs>\
         <g id='{id}'>{states}\
         <ui:button id='{id}_opt' tabstop='true' x='{button_left}' y='{button_top}' width='238' height='55' \
         on='#{id}_check_normal' on_focus='#{id}_check_focus' on_over='#{id}_check_over' on_focusover='#{id}_check_focusover' \
         off='#{id}_uncheck_normal' off_focus='#{id}_uncheck_focus' off_over='#{id}_uncheck_over' off_focusover='#{id}_uncheck_focusover'/></g>",
        image("n", left, top, width, ""),
        image("c", left, top, width, ""),
        image("o", glow_left, glow_top, 244, " filter='url(#Add)'"),
    )
}

fn label_pixels(area: [f32; 4], [scale_x, scale_y]: [f32; 2]) -> [f32; 4] {
    let [left, top, right, bottom] = area;
    let [x, y] = LABELS_AT;
    let pixels = |units: f32, scale: f32| units / LABELS_WIDTH / scale;
    [
        pixels(left - x, scale_x),
        pixels(top - y, scale_y),
        pixels(right - x, scale_x),
        pixels(bottom - y, scale_y),
    ]
}

fn without_old_label(mut picture: Layer) -> Layer {
    if let Content::Picture(tiles) = picture.content {
        picture.content = Content::Holed {
            tiles,
            hole: label_pixels(OLD_LABEL_BOX, picture.scale),
        };
    }
    picture
}

fn arrow(mut picture: Layer) -> Layer {
    if let Content::Picture(tiles) = picture.content {
        picture.content = Content::Part {
            tiles,
            part: label_pixels(ARROW_BOX, picture.scale),
        };
    }
    picture
}

fn own_labels(placed: &Placed<'_>, picture: &Layer, opacity: f32) -> [Layer; 3] {
    let [left, top, right, bottom] = placed.rect;
    let down = ADULT_ARROW_DOWN * 0.8;
    let rect = [left, top + down, right, bottom + down];
    [
        layer(
            placed,
            rect,
            Tween::constant(opacity),
            arrow(picture.clone()),
        ),
        switch_label(BRANCH_LABEL, BRANCH_LABEL_BOX, opacity),
        switch_label(ADULT_LABEL, ADULT_LABEL_BOX, opacity),
    ]
}

fn switch_label(text: &str, area: [f32; 4], opacity: f32) -> Layer {
    let [left, top, right, bottom] = area.map(|units| units * 0.8);
    let [left, top] = dialog::to_display([left, top]);
    let [right, bottom] = dialog::to_display([right, bottom]);
    crate::text_layer(Content::Labels(vec![Label {
        text: text.to_owned(),
        size: LABEL_SIZE,
        rect: [left, top, right, bottom],
        shift: [0.0; 2],
        slant: LABEL_SLANT,
        colour: [1.0; 4],
        opacity,
        centred: false,
        caret: None,
    }]))
}

fn chara(id: &str) -> Option<&'static str> {
    let number: usize = id
        .strip_prefix("chara")?
        .strip_suffix("_chk")?
        .parse()
        .ok()?;
    config::CHARAS.get(number.checked_sub(1)?).copied()
}

/// The PC's voice and env speakers take no pointer, though their test files exist.
fn inert(id: &str) -> bool {
    matches!(id, "playvoice_chk" | "playenv_chk")
}

fn no_character(id: &str) -> bool {
    id.starts_with("chara") && id.ends_with("_chk") && chara(id).is_none()
}

fn slider(id: &str) -> Option<&'static str> {
    Some(match id.strip_suffix("_vol")? {
        "textspeed" => "MessageSpeed",
        "autospeed" => "AutoSpeed",
        "window" => "MessageOpacity",
        "master" => "Sound/Master",
        "bgm" => "Sound/BGM",
        "voice" => "Sound/Voice",
        "env" => "Sound/Env",
        "se" => "Sound/SE",
        "systemse" => "Sound/SystemSE",
        "movie" => "Sound/Movie",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speaker {
    Se,
    /// The button never stays on.
    SystemSe,
    Movie,
}

impl Speaker {
    fn of(id: &str) -> Option<Self> {
        Some(match id.strip_prefix("play")?.strip_suffix("_chk")? {
            "se" => Self::Se,
            "systemse" => Self::SystemSe,
            "movie" => Self::Movie,
            _ => return None,
        })
    }
}

pub const PREVIEW: &str = "screen/config/preview.webm";
pub const CLOSE_FADE: Micros = 300_000;
/// In display pixels.
pub const PREVIEW_BOX: (u16, u16) = (144, 82);
const PREVIEW_RECT: &str = "moviepreview";
const MOVIE_SPEAKER: &str = "playmovie_chk";

const fn black() -> Layer {
    Layer {
        content: Content::Fill {
            colour: [0, 0, 0, 255],
            rect: [0.0, 0.0, 960.0, 544.0],
        },
        scale: [1.0, 1.0],
        turn: 0.0,
        offset: [0.0, 0.0],
        opacity: Tween::constant(1.0),
        blend: Blend::Alpha,
        filter: None,
        standard: None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Set {
        key: &'static str,
        value: &'static str,
    },
    Switch(Switch, bool),
    Toggle {
        key: &'static str,
    },
    Slide {
        key: &'static str,
        value: String,
    },
    Test(Speaker),
    Close,
}

pub struct ConfigScreen {
    pub page: Page,
    /// The page shown before and when the switch started.
    pub switched: Option<(Page, Micros)>,
    /// The crossfade starts at the new page's first whole frame.
    fade_waits: bool,
    /// The new page has just drawn its first whole frame, so the button under the pointer is entered again.
    page_live: bool,
    frame: Option<Dialog>,
    pages: Vec<(Page, Dialog)>,
    /// `buttons` keys by place here.
    ids: Vec<String>,
    buttons: Buttons<usize>,
    /// The layers last drawn, so their pictures stay resident while the screen is open.
    drawn: Vec<Layer>,
    reported: Vec<String>,
    /// The pointer is down: its lift ends what the press began.
    held: bool,
    /// The slider's id, the press's display x and the value then.
    drag: Option<(String, f32, f32)>,
    /// The slider's id, the pointer's display x, whether it steps up, and when it steps next.
    held_step: Option<(String, f32, bool, Micros)>,
    pointer: Option<[f32; 2]>,
    knob_over: KnobOver<String>,
    /// Kept resident while the screen is open, so a press starts it on its frame.
    preview: Option<Box<Layer>>,
    preview_start: Option<Micros>,
    pub switches: Switches,
}

const REPEAT_FIRST: Micros = 500_000;
const REPEAT_NEXT: Micros = 100_000;

impl ConfigScreen {
    #[must_use]
    pub fn tap_targets(&self) -> Vec<(String, [f32; 4])> {
        self.frame
            .iter()
            .chain(self.dialog(self.page))
            .flat_map(|dialog| dialog.boxes(ORIGIN))
            .map(|(id, rect)| (id.to_owned(), rect))
            .collect()
    }

    #[must_use]
    pub fn new(page: Page) -> Self {
        Self {
            page,
            switched: None,
            fade_waits: false,
            page_live: false,
            frame: None,
            pages: Vec::new(),
            ids: Vec::new(),
            buttons: Buttons::new([], None, 0),
            drawn: Vec::new(),
            reported: Vec::new(),
            held: false,
            drag: None,
            held_step: None,
            pointer: None,
            knob_over: KnobOver::default(),
            preview: None,
            preview_start: None,
            switches: Switches::default(),
        }
    }

    #[must_use]
    pub const fn previewing(&self) -> bool {
        self.preview_start.is_some()
    }

    #[must_use]
    pub fn preview(&self) -> Option<&Layer> {
        self.preview.as_deref()
    }

    pub const fn start_preview(&mut self, time: Micros) -> bool {
        if self.preview.is_none() {
            return false;
        }
        self.preview_start = Some(time);
        true
    }

    pub const fn stop_preview(&mut self) -> bool {
        self.preview_start.take().is_some()
    }

    pub fn end_preview(&mut self, time: Micros) -> bool {
        let Some(start) = self.preview_start else {
            return false;
        };
        let Some(Content::Movie { length, .. }) = self.preview.as_ref().map(|layer| &layer.content)
        else {
            return false;
        };
        if time < start + length {
            return false;
        }
        self.preview_start = None;
        true
    }

    fn preview_layer(&self, start: Micros) -> Result<Option<Layer>, String> {
        let Some(mut layer) = self.preview.as_deref().cloned() else {
            return Ok(None);
        };
        let Some(page) = self.dialog(Page::Sound) else {
            return Ok(None);
        };
        let [left, top, right, bottom] = page
            .rect(PREVIEW_RECT)
            .ok_or_else(|| format!("{PREVIEW_RECT}: not on the sound page"))?;
        let Content::Movie { tile, .. } = &layer.content else {
            return Err(format!("{PREVIEW}: not a movie"));
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "a movie's size is far below 2^24"
        )]
        let [width, height] = tile.shown.map(|side| side as f32);
        layer.scale = [
            (right - left) * dialog::SCALE / width,
            (bottom - top) * dialog::SCALE / height,
        ];
        layer.offset = dialog::to_display([left, top]);
        layer.start_movie(start);
        layer.play_once();
        Ok(Some(layer))
    }

    /// True once the frame and the page are both read.
    pub fn load(&mut self, pictures: &mut impl Pictures) -> Result<bool, String> {
        if self.frame.is_none() {
            let Some(frame) = Dialog::load(pictures, SVG)? else {
                return Ok(false);
            };
            self.frame = Some(frame);
            self.know_ids(self.page);
        }
        if self.dialog(self.page).is_some() {
            return Ok(true);
        }
        let svg = self.page.svg();
        let loaded = if self.page == Page::Game {
            Dialog::load_edited(pictures, &svg, Edit::GameSwitches)?
        } else {
            Dialog::load(pictures, &svg)?
        };
        let Some(page) = loaded else {
            return Ok(false);
        };
        self.pages.push((self.page, page));
        self.know_ids(self.page);
        if self.buttons.focus().is_none() {
            self.focus_first(0);
        }
        Ok(true)
    }

    fn focus_first(&mut self, time: Micros) {
        let first = self
            .dialog(self.page)
            .and_then(|page| page.tab_stops().next());
        let focus = first.and_then(|id| self.key(id));
        self.buttons.set(time, focus, self.buttons.over());
    }

    fn know_ids(&mut self, page: Page) {
        let frame = self.frame.iter();
        let page = self.dialog(page).into_iter();
        let fresh: Vec<String> = frame
            .chain(page)
            .flat_map(Dialog::button_ids)
            .filter(|id| !self.ids.iter().any(|each| each == id))
            .map(str::to_owned)
            .collect();
        self.ids.extend(fresh);
        self.buttons.resize(0..self.ids.len(), 0);
    }

    fn key(&self, id: &str) -> Option<usize> {
        self.ids.iter().position(|each| each == id)
    }

    fn stops(&self) -> Vec<usize> {
        let frame = self.frame.iter().flat_map(Dialog::tab_stops);
        let page = self
            .dialog(self.page)
            .into_iter()
            .flat_map(Dialog::tab_stops);
        frame
            .filter(|id| *id != CLOSE)
            .chain(page)
            .chain([CLOSE])
            .filter_map(|id| self.key(id))
            .collect()
    }

    fn dialog(&self, page: Page) -> Option<&Dialog> {
        self.pages
            .iter()
            .find(|(each, _)| *each == page)
            .map(|(_, dialog)| dialog)
    }

    #[must_use]
    pub fn crossfade(&self, time: Micros) -> (f32, Option<(Page, f32)>) {
        let Some((old, at)) = self.switched else {
            return (1.0, None);
        };
        let elapsed = time.saturating_sub(at).min(CROSSFADE);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a fraction of 300 ms in us, far below 2^24"
        )]
        let alpha = elapsed as f32 / CROSSFADE as f32;
        if alpha >= 1.0 {
            return (1.0, None);
        }
        (alpha, Some((old, 1.0 - alpha)))
    }

    #[must_use]
    pub fn checked(&self, system: &System, id: &str) -> bool {
        if id == MOVIE_SPEAKER {
            return self.previewing();
        }
        if let Some(page) = Page::of_tab(id) {
            return page == self.page;
        }
        if let Some(key) = chara(id) {
            return config::flag(system, key);
        }
        if let Some((switch, on)) = Switch::of(id) {
            return self.switches.on(switch) == on;
        }
        option(id).is_some_and(|(key, value)| config::get(system, key) == value)
    }

    fn hit(&self, x: f32, y: f32) -> Option<String> {
        let frame = self.frame.as_ref()?;
        let page = self.dialog(self.page);
        frame
            .hits(ORIGIN, x, y)
            .chain(page.into_iter().flat_map(|page| page.hits(ORIGIN, x, y)))
            .find(|&id| !inert(id))
            .map(str::to_owned)
    }

    pub fn input(
        &mut self,
        time: Micros,
        input: Input,
        system: &System,
    ) -> (Option<SystemSe>, Option<Command>) {
        if let Input::Hover { x, y } | Input::Press { x, y } | Input::Tap { x, y } = input {
            self.pointer = Some([x, y]);
        }
        let id = match input {
            Input::Hover { x, .. } if self.drag.is_some() => {
                return (None, self.drag_to(system, x));
            }
            Input::Hover { x, .. } if self.held_step.is_some() => {
                if let Some((_, held_x, ..)) = &mut self.held_step {
                    *held_x = x;
                }
                return (None, None);
            }
            Input::Press { x, y } => {
                self.held = true;
                let Some(id) = self.hit(x, y) else {
                    return (None, None);
                };
                return (None, self.press_slider(time, system, &id, x));
            }
            Input::Hover { x, y } => {
                let id = self.hit(x, y);
                let over = id.as_deref().and_then(|id| self.key(id));
                // As on the PC, a slider sounds on its knob alone.
                let enters = self.buttons.hover(time, over);
                let button = id.as_deref().is_some_and(|id| slider(id).is_none());
                return ((enters && button).then_some(SystemSe::Mouseover), None);
            }
            Input::Back | Input::Forward => return (self.step(time, input.forward()), None),
            Input::Left | Input::Right => {
                if let Some(set) = self.nudge(system, input.forward()) {
                    return (None, Some(set));
                }
                return (self.step(time, input.forward()), None);
            }
            Input::PagePrev | Input::PageNext => {
                let turned = self.turned(input == Input::PageNext);
                let pressed = self.press(time, &format!("tab_{}_opt", turned.name()));
                // The PC has no L and R. Its page turns leave the focus on nothing.
                self.focus_first(time);
                return pressed;
            }
            Input::Tap { x, y } => {
                self.drag = None;
                self.held_step = None;
                let held = std::mem::take(&mut self.held);
                let id = self.hit(x, y);
                if let Some(key) = id.as_deref().and_then(|id| self.key(id)) {
                    self.buttons.set(time, Some(key), self.buttons.over());
                }
                if let Some(slider) = id.as_deref().filter(|id| slider(id).is_some()) {
                    // The press did the slider's work. A lift with no press before is both.
                    let set = if held {
                        None
                    } else {
                        self.press_slider(time, system, slider, x)
                    };
                    self.drag = None;
                    return (None, set);
                }
                id
            }
            Input::Confirm => self
                .buttons
                .focus()
                .and_then(|key| self.ids.get(key).cloned()),
            Input::Cancel => return (Some(SystemSe::Cancel), Some(Command::Close)),
            _ => None,
        };
        let Some(id) = id else {
            return (None, None);
        };
        self.press(time, &id)
    }

    /// The PC plays `mouseover` again when a new page shows under a resting pointer.
    pub fn page_arrival(&mut self, time: Micros) -> Option<SystemSe> {
        if !std::mem::take(&mut self.page_live) {
            return None;
        }
        let over = self.buttons.over()?;
        let [x, y] = self.pointer?;
        let id = self.hit(x, y).filter(|id| slider(id).is_none())?;
        let key = self.key(&id)?;
        self.buttons.set(time, self.buttons.focus(), None);
        let enters = self.buttons.hover(time, Some(key));
        (enters && over == key).then_some(SystemSe::Mouseover)
    }

    pub fn knob(&mut self, time: Micros, system: &System) -> Option<SystemSe> {
        let [x, y] = self.pointer?;
        let on = self.hit(x, y).filter(|id| self.on_knob(system, id, x));
        self.knob_over
            .update(time, on, self.drag.is_some())
            .then_some(SystemSe::Mouseover)
    }

    fn on_knob(&self, system: &System, id: &str, x: f32) -> bool {
        let Some(key) = slider(id) else {
            return false;
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "a slider's value is at most 100"
        )]
        let value = config::int(system, key) as f32;
        self.dialog(self.page)
            .and_then(|page| page.slider_side(id, x, value))
            == Some(None)
    }

    fn step(&mut self, time: Micros, forward: bool) -> Option<SystemSe> {
        let stops = self.stops();
        self.buttons
            .step(time, &stops, forward)
            .then_some(SystemSe::Focus)
    }

    fn nudge(&self, system: &System, up: bool) -> Option<Command> {
        let id = self.ids.get(self.buttons.focus()?)?;
        let key = slider(id)?;
        #[expect(
            clippy::cast_precision_loss,
            reason = "a slider's value is at most 100"
        )]
        let value = config::int(system, key) as f32;
        let value = self.dialog(self.page)?.slider_line(id, value, up)?;
        Some(Command::Slide {
            key,
            value: value.to_string(),
        })
    }

    fn turned(&self, up: bool) -> Page {
        let at = Page::ALL
            .iter()
            .position(|(page, _)| *page == self.page)
            .unwrap_or(0);
        let count = Page::ALL.len();
        let next = if up { at + 1 } else { at + count - 1 } % count;
        Page::ALL[next].0
    }

    #[must_use]
    pub fn drawn(&self) -> &[Layer] {
        &self.drawn
    }

    /// A page still loading keeps the last whole frame on show.
    pub fn draw(
        &mut self,
        frame: u64,
        time: Micros,
        system: &System,
        pictures: &mut impl Pictures,
        missing: &mut Vec<(u64, String)>,
    ) -> Vec<Layer> {
        if self.fade_waits
            && let Some((_, at)) = &mut self.switched
        {
            *at = time;
        }
        let mut failed = Vec::new();
        match self.load(pictures) {
            Ok(true) => {}
            Ok(false) => return self.drawn.clone(),
            Err(error) => failed.push(error),
        }
        let (alpha, old) = self.crossfade(time);
        let Some(frame_dialog) = self.frame.as_ref() else {
            return self.drawn.clone();
        };
        let frame_placed = frame_dialog.resolve(|id| self.state(system, id, time));
        let value = |id: &str| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a slider's value is at most 100"
            )]
            slider(id).map(|key| config::int(system, key) as f32)
        };
        let pages: Vec<_> = old
            .into_iter()
            .chain([(self.page, alpha)])
            .filter_map(|(page, alpha)| {
                let dialog = self.dialog(page)?;
                Some((
                    dialog,
                    dialog.resolve_sliders(|id| self.state(system, id, time), value),
                    alpha,
                ))
            })
            .collect();
        let groups = std::iter::once((frame_dialog, frame_placed.iter().collect::<Vec<_>>(), 1.0))
            .chain(
                pages
                    .iter()
                    .map(|(dialog, placed, alpha)| (*dialog, placed.iter().collect(), *alpha)),
            );
        let mut layers = vec![black()];
        let mut loading = false;
        for (dialog, placed, alpha) in groups {
            for placed in placed {
                let Paint::Picture(href) = placed.paint else {
                    continue;
                };
                if placed.button.is_some_and(no_character) {
                    continue;
                }
                let labels = href == LABELS_PICTURE;
                match pictures.screen_picture(&dialog.picture(href)) {
                    Ok(Some(picture)) => {
                        let opacity = placed.opacity * alpha;
                        let picture = if labels {
                            layers.extend(own_labels(placed, &picture, opacity));
                            without_old_label(picture)
                        } else {
                            picture
                        };
                        layers.push(layer(
                            placed,
                            placed.rect,
                            Tween::constant(opacity),
                            picture,
                        ));
                    }
                    Ok(None) => loading = true,
                    Err(error) => failed.push(error),
                }
            }
        }
        if self.page == Page::Sound && self.preview.is_none() {
            match pictures.screen_movie(PREVIEW) {
                Ok(preview) => self.preview = preview.map(Box::new),
                Err(error) => failed.push(error),
            }
        }
        // The movie draws over the page, as on the PC.
        if let Some(start) = self.preview_start {
            match self.preview_layer(start) {
                Ok(preview) => layers.extend(preview),
                Err(error) => failed.push(error),
            }
        }
        for error in failed {
            if !self.reported.contains(&error) {
                missing.push((frame, format!("config screen: {error}")));
                self.reported.push(error);
            }
        }
        if loading && !self.drawn.is_empty() {
            return self.drawn.clone();
        }
        self.page_live = std::mem::take(&mut self.fade_waits);
        self.drawn.clone_from(&layers);
        layers
    }

    fn state(&self, system: &System, id: &str, time: Micros) -> (&'static str, f32) {
        #[expect(
            clippy::cast_precision_loss,
            reason = "an animate's seconds, far below 2^24 us"
        )]
        let seconds = |since: Micros| since as f32 / 1_000_000.0;
        if slider(id).is_some() {
            if let Some(since) = self.knob_over.since(&id.to_owned()) {
                return ("slider-over", seconds(time.saturating_sub(since)));
            }
            let focused = self.key(id).map(|key| self.buttons.state(key, time, true));
            return match focused {
                Some((name, since)) if name.contains("focus") => ("slider-focus", seconds(since)),
                _ => ("slider-normal", 0.0),
            };
        }
        let checked = self.checked(system, id);
        let Some(key) = self.key(id) else {
            return (if checked { "on" } else { "off" }, 0.0);
        };
        let (name, since) = self.buttons.state(key, time, true);
        let name = match (checked, name) {
            (false, name) => name,
            (true, "off_focus") => "on_focus",
            (true, "off_over") => "on_over",
            (true, "off_focusover") => "on_focusover",
            (true, _) => "on",
        };
        (name, seconds(since))
    }

    /// On the knob a press starts a drag. On the track it steps the value one `page` toward the pointer.
    fn press_slider(&mut self, time: Micros, system: &System, id: &str, x: f32) -> Option<Command> {
        let key = slider(id)?;
        if let Some(focus) = self.key(id) {
            self.buttons.set(time, Some(focus), self.buttons.over());
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "a slider's value is at most 100"
        )]
        let value = config::int(system, key) as f32;
        let page = self.dialog(self.page)?;
        let Some(up) = page.slider_side(id, x, value)? else {
            self.drag = Some((id.to_owned(), x, value));
            return None;
        };
        let stepped = page.slider_step(id, value, up)?;
        if self.held {
            self.held_step = Some((id.to_owned(), x, up, time + REPEAT_FIRST));
        }
        Some(Command::Slide {
            key,
            value: stepped.to_string(),
        })
    }

    /// A held track steps until the knob reaches the pointer.
    pub fn repeat(&mut self, time: Micros, system: &System) -> Option<Command> {
        let (id, x, up, next) = self.held_step.as_ref()?;
        if time < *next {
            return None;
        }
        let key = slider(id)?;
        #[expect(
            clippy::cast_precision_loss,
            reason = "a slider's value is at most 100"
        )]
        let value = config::int(system, key) as f32;
        let page = self.dialog(self.page)?;
        let side = page.slider_side(id, *x, value)?;
        let stepped = (side == Some(*up))
            .then(|| page.slider_step(id, value, *up))
            .flatten()
            .filter(|stepped| stepped.to_bits() != value.to_bits());
        if let Some((.., next)) = &mut self.held_step {
            *next = time + REPEAT_NEXT;
        }
        stepped.map(|stepped| Command::Slide {
            key,
            value: stepped.to_string(),
        })
    }

    fn drag_to(&self, system: &System, x: f32) -> Option<Command> {
        let (id, from_x, from_value) = self.drag.as_ref()?;
        let key = slider(id)?;
        let value = self
            .dialog(self.page)?
            .slider_drag(id, x, *from_x, *from_value)?;
        #[expect(
            clippy::cast_precision_loss,
            reason = "a slider's value is at most 100"
        )]
        let now = config::int(system, key) as f32;
        (value.to_bits() != now.to_bits()).then(|| Command::Slide {
            key,
            value: value.to_string(),
        })
    }

    fn press(&mut self, time: Micros, id: &str) -> (Option<SystemSe>, Option<Command>) {
        if id == CLOSE {
            return (Some(SystemSe::Cancel), Some(Command::Close));
        }
        if let Some(page) = Page::of_tab(id) {
            if page == self.page {
                return (None, None);
            }
            self.switched = Some((self.page, time));
            self.fade_waits = true;
            self.preview_start = None;
            self.page = page;
            return (Some(SystemSe::Page), None);
        }
        if let Some(speaker) = Speaker::of(id) {
            return (None, Some(Command::Test(speaker)));
        }
        if let Some(key) = chara(id) {
            return (Some(SystemSe::Check), Some(Command::Toggle { key }));
        }
        if let Some((switch, on)) = Switch::of(id) {
            return (Some(SystemSe::Check), Some(Command::Switch(switch, on)));
        }
        let Some((key, value)) = option(id) else {
            return (None, None);
        };
        (Some(SystemSe::Check), Some(Command::Set { key, value }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Svg(bool);

    impl Pictures for Svg {
        fn picture(&mut self, name: &str) -> Result<Option<scene::Layer>, String> {
            Err(format!("no picture {name}"))
        }

        fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, crate::MaskError> {
            Err(crate::MaskError::Failed(format!("no mask {name}")))
        }

        fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
            let body = match path {
                SVG => {
                    "<image x='0' y='0' width='1280' height='720' xlink:href='./back.png'/>
                    <ui:button id='tab_game_opt' tabstop='true' x='51' y='0' width='286' height='68' off='#a'/>
                    <ui:button id='tab_text_opt' tabstop='true' x='348' y='0' width='286' height='68' off='#a'/>
                    <ui:button id='close_btn' x='944' y='673' width='284' height='47' off='#a'/>"
                }
                "screen/config/game.svg" => {
                    "<ui:button id='aspect_16_9_opt' tabstop='true' x='696' y='221' width='238' height='55' on='#a' off='#a'/>
                    <ui:button id='aspect_4_3_opt' tabstop='true' x='947' y='221' width='238' height='55' on='#a' off='#a'/>
                    <ui:button id='voicecut_yes_opt' tabstop='true' x='696' y='341' width='238' height='55' on='#a' off='#a'/>"
                }
                "screen/config/text.svg" => {
                    "<image x='0' y='100' width='1280' height='520' xlink:href='./page.png'/>
                    <ui:button id='skspeed_normal_opt' tabstop='true' x='696' y='461' width='238' height='55' off='#a'/>
                    <ui:button id='skspeed_high_opt' tabstop='true' x='947' y='461' width='238' height='55' off='#a'/>
                    <ui:scrollbar id='autospeed_vol' tabstop='true' x='100' y='349' width='493' height='36' min='0' max='100' page='10' bar='29' slider-normal='knob'/>
                    <use id='knob' xlink:href='#a'/>
                    <ui:button id='chara02_chk' x='50' y='171' width='121' height='151' off='#a'/>"
                }
                _ => return Err(format!("no screen {path}")),
            };
            Ok(Some(format!(
                "<svg width='640px' height='360px'><g transform='scale(0.8)'>{body}<g id='a'><image x='0' y='0' width='10' height='10' xlink:href='./tab.png'/></g></g></svg>"
            )))
        }

        fn screen_picture(&mut self, path: &str) -> Result<Option<scene::Layer>, String> {
            if self.0 && path.ends_with("page.dzi") {
                return Ok(None);
            }
            let shade = match path {
                "screen/config/back.dzi" => 1,
                "screen/config/page.dzi" => 2,
                _ => 3,
            };
            let mut layer = black();
            layer.content = Content::Fill {
                colour: [shade, 0, 0, 255],
                rect: [0.0; 4],
            };
            Ok(Some(layer))
        }
    }

    fn shades(layers: &[Layer]) -> Vec<u8> {
        layers
            .iter()
            .filter_map(|layer| match layer.content {
                Content::Fill { colour, .. } => Some(colour[0]),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_page_draws_over_the_whole_frame_over_black() {
        let mut screen = ConfigScreen::new(Page::Text);
        let system = System::default();
        let mut missing = Vec::new();
        let layers = screen.draw(0, 0, &system, &mut Svg(false), &mut missing);
        assert_eq!(shades(&layers), [0, 1, 3, 3, 3, 2, 3, 3, 3, 3]);
        assert!(missing.is_empty(), "{missing:?}");

        screen.input(1, centre(51.0, 0.0, 286.0, 68.0), &System::default());
        let loading = screen.draw(1, CROSSFADE * 2, &system, &mut Svg(true), &mut missing);
        assert_eq!(shades(&loading), shades(&layers));
    }

    #[test]
    fn the_game_and_voice_pages_show_their_values() {
        let mut system = System::default();
        let screen = ConfigScreen::new(Page::Game);
        assert!(!screen.checked(&system, "branch_yes_opt"));
        assert!(screen.checked(&system, "branch_no_opt"));
        for (item, on, off) in [
            ("cheffect", "normal", "high"),
            ("cgeffect", "normal", "high"),
            ("mweffect", "normal", "high"),
            ("aspect", "16_9", "4_3"),
            ("voicecut", "yes", "no"),
            ("savecomment", "yes", "no"),
            ("autosave", "yes", "no"),
        ] {
            assert!(
                screen.checked(&system, &format!("{item}_{on}_opt")),
                "{item}"
            );
            assert!(
                !screen.checked(&system, &format!("{item}_{off}_opt")),
                "{item}"
            );
        }
        assert!(screen.checked(&system, "chara01_chk"));
        assert!(screen.checked(&system, "chara22_chk"));
        assert!(no_character("chara23_chk") && !no_character("chara22_chk"));

        let mut screen = ConfigScreen::new(Page::Text);
        assert!(screen.load(&mut Svg(false)).unwrap());
        let (sound, command) =
            screen.input(1, centre(50.0, 171.0, 121.0, 151.0), &System::default());
        assert_eq!(sound, Some(SystemSe::Check));
        assert_eq!(
            command,
            Some(Command::Toggle {
                key: "Voice/CHARA02"
            })
        );
        config::set(&mut system, "Voice/CHARA02", "FALSE".to_owned());
        assert!(!screen.checked(&system, "chara02_chk"));
        assert!(screen.checked(&system, "chara01_chk"));
    }

    #[test]
    fn a_crossfade_starts_on_the_new_pages_first_whole_frame() {
        let mut screen = ConfigScreen::new(Page::Text);
        let system = System::default();
        let mut missing = Vec::new();
        screen.draw(0, 0, &system, &mut Svg(false), &mut missing);
        screen.input(1_000, centre(51.0, 0.0, 286.0, 68.0), &System::default());
        screen.draw(1, 500_000, &system, &mut Svg(true), &mut missing);
        screen.draw(2, 900_000, &system, &mut Svg(false), &mut missing);
        assert_eq!(screen.crossfade(900_000), (0.0, Some((Page::Text, 1.0))));
        assert_eq!(screen.crossfade(900_000 + CROSSFADE), (1.0, None));
    }

    fn centre(x: f32, y: f32, width: f32, height: f32) -> Input {
        let [x, y] = crate::dialog::to_display([(x + width / 2.0) * 0.8, (y + height / 2.0) * 0.8]);
        Input::Tap { x, y }
    }

    #[test]
    fn an_option_applies_on_its_click_and_close_closes() {
        let mut screen = ConfigScreen::new(Page::Text);
        assert!(screen.load(&mut Svg(false)).unwrap());
        let mut system = System::default();
        assert!(screen.checked(&system, "skspeed_normal_opt"));

        let (sound, command) =
            screen.input(1, centre(947.0, 461.0, 238.0, 55.0), &System::default());
        assert_eq!(sound, Some(SystemSe::Check));
        let Some(Command::Set { key, value }) = command else {
            panic!("the click sets an item: {command:?}");
        };
        config::set(&mut system, key, value.to_owned());
        assert!(screen.checked(&system, "skspeed_high_opt"));
        assert!(!screen.checked(&system, "skspeed_normal_opt"));

        let close = screen.input(2, centre(944.0, 673.0, 284.0, 47.0), &System::default());
        assert_eq!(close, (Some(SystemSe::Cancel), Some(Command::Close)));
        let escape = screen.input(3, Input::Cancel, &System::default());
        assert_eq!(escape, (Some(SystemSe::Cancel), Some(Command::Close)));
    }

    #[test]
    fn the_aspect_row_takes_the_focus_a_press_and_a_tap() {
        let mut system = System::default();
        let standard = Command::Set {
            key: "AspectRatio",
            value: "4:3",
        };
        config::set(&mut system, "AspectRatio", "16:9".to_owned());
        let mut screen = ConfigScreen::new(Page::Game);
        let mut missing = Vec::new();
        let layers = screen.draw(0, 0, &system, &mut Svg(false), &mut missing);
        assert!(missing.is_empty(), "{missing:?}");
        let row = &layers[layers.len() - 5..layers.len() - 2];
        assert!(
            row.iter()
                .all(|layer| layer.opacity.to.to_bits() == 1.0_f32.to_bits())
        );

        let focused = |screen: &ConfigScreen| {
            let id = screen.buttons.focus().and_then(|key| screen.ids.get(key));
            id.cloned().unwrap_or_default()
        };
        assert_eq!(focused(&screen), "aspect_16_9_opt");
        screen.input(1, Input::Right, &system);
        assert_eq!(focused(&screen), "aspect_4_3_opt");
        let pressed = screen.input(2, Input::Confirm, &system);
        assert_eq!(pressed, (Some(SystemSe::Check), Some(standard.clone())));

        let tap = centre(947.0, 221.0, 238.0, 55.0);
        let tapped = screen.input(3, tap, &system);
        assert_eq!(tapped, (Some(SystemSe::Check), Some(standard)));
        config::set(&mut system, "AspectRatio", "4:3".to_owned());
        assert!(screen.checked(&system, "aspect_4_3_opt"));
    }

    #[test]
    fn a_held_track_steps_again_after_500_ms_then_every_100_ms() {
        let mut screen = ConfigScreen::new(Page::Text);
        assert!(screen.load(&mut Svg(false)).unwrap());
        let mut system = System::default();
        let [x, y] = crate::dialog::to_display([592.0 * 0.8, 367.0 * 0.8]);
        let slid = |system: &mut System, command: Option<Command>| {
            let Some(Command::Slide { key, value }) = command else {
                return None;
            };
            config::set(system, key, value.clone());
            Some(value)
        };
        let press = screen.input(0, Input::Press { x, y }, &system).1;
        assert_eq!(slid(&mut system, press).as_deref(), Some("60"));
        let mut steps = Vec::new();
        for time in (0..=1_000_000).step_by(1_000) {
            let held = screen.repeat(time, &system);
            if let Some(value) = slid(&mut system, held) {
                steps.push((time, value));
            }
        }
        assert_eq!(
            steps,
            [
                (500_000, "70".to_owned()),
                (600_000, "80".to_owned()),
                (700_000, "90".to_owned()),
                (800_000, "100".to_owned())
            ],
            "the knob at 100 sits under the pointer: no step past it"
        );
        config::set(&mut system, "AutoSpeed", "50".to_owned());
        assert_eq!(
            screen.input(1_000_001, Input::Tap { x, y }, &system).1,
            None
        );
        assert_eq!(
            screen.repeat(2_000_000, &system),
            None,
            "the lift ended the hold"
        );
    }

    #[test]
    fn a_slider_steps_on_its_track_and_its_knob_follows_a_drag() {
        let mut screen = ConfigScreen::new(Page::Text);
        assert!(screen.load(&mut Svg(false)).unwrap());
        let mut system = System::default();
        let point = |x: f32| crate::dialog::to_display([x * 0.8, 367.0 * 0.8]);
        let tap = |x: f32| {
            let [x, y] = point(x);
            Input::Tap { x, y }
        };
        let slide = |value: &str| {
            Some(Command::Slide {
                key: "AutoSpeed",
                value: value.to_owned(),
            })
        };
        assert_eq!(
            screen.input(1, tap(101.0), &system).1,
            slide("40"),
            "a page down, not a jump to 0"
        );
        assert_eq!(screen.input(2, tap(592.0), &system).1, slide("60"));

        let [x, y] = point(340.0);
        assert_eq!(
            screen.input(3, Input::Press { x, y }, &system).1,
            None,
            "on the knob"
        );
        let tenth = point(340.0 + 46.4)[0];
        assert_eq!(
            screen.input(4, Input::Hover { x: tenth, y }, &system).1,
            slide("60")
        );
        config::set(&mut system, "AutoSpeed", "60".to_owned());
        assert_eq!(
            screen.input(5, Input::Hover { x: tenth, y }, &system).1,
            None,
            "the value stands"
        );
        let below = point(0.0)[0];
        assert_eq!(
            screen.input(6, Input::Hover { x: below, y }, &system).1,
            slide("0"),
            "held in its range"
        );
        assert_eq!(
            screen.input(7, Input::Tap { x: below, y }, &system).1,
            None,
            "the lift"
        );
        assert_eq!(
            screen.input(8, Input::Hover { x: tenth, y }, &system).1,
            None,
            "the drag ended"
        );
    }

    #[test]
    fn a_knob_shows_its_over_state_under_the_pointer_and_its_focus_state_focused() {
        let mut screen = ConfigScreen::new(Page::Text);
        assert!(screen.load(&mut Svg(false)).unwrap());
        let mut system = System::default();
        config::set(&mut system, "AutoSpeed", "50".to_owned());
        let point = |x: f32| crate::dialog::to_display([x * 0.8, 367.0 * 0.8]);
        let hover = |screen: &mut ConfigScreen, system: &System, time, x: f32| {
            let [x, y] = point(x);
            let (sound, _) = screen.input(time, Input::Hover { x, y }, system);
            assert_eq!(sound, None, "a slider's own hover sound is its knob's");
            screen.knob(time, system)
        };
        let knob = |screen: &ConfigScreen, system: &System, time| {
            screen.state(system, "autospeed_vol", time)
        };
        assert_eq!(hover(&mut screen, &system, 1, 300.0), None, "the track");
        assert_eq!(knob(&screen, &system, 1).0, "slider-normal");
        assert_eq!(
            hover(&mut screen, &system, 10, 346.5),
            Some(SystemSe::Mouseover)
        );
        assert_eq!(hover(&mut screen, &system, 20, 350.0), None, "once");
        assert_eq!(knob(&screen, &system, 100_010), ("slider-over", 0.1));
        assert_eq!(hover(&mut screen, &system, 30, 300.0), None);
        assert_eq!(knob(&screen, &system, 30).0, "slider-normal", "left");

        let [x, y] = point(390.0);
        screen.input(40, Input::Press { x, y }, &system);
        assert_eq!(screen.knob(40, &system), None, "not yet applied");
        config::set(&mut system, "AutoSpeed", "60".to_owned());
        assert_eq!(screen.knob(41, &system), Some(SystemSe::Mouseover));
        screen.input(42, Input::Tap { x, y }, &system);

        hover(&mut screen, &system, 50, 0.0);
        let key = screen.key("autospeed_vol").unwrap();
        screen.buttons.set(60, Some(key), None);
        assert_eq!(knob(&screen, &system, 500_050), ("slider-focus", 0.5));
    }

    #[test]
    fn the_pad_steps_the_focus_moves_a_focused_slider_and_turns_the_tabs() {
        let system = System::default();
        let mut screen = ConfigScreen::new(Page::Text);
        assert!(screen.load(&mut Svg(false)).unwrap());
        let focused =
            |screen: &ConfigScreen| screen.buttons.focus().map(|key| screen.ids[key].clone());
        assert_eq!(
            focused(&screen).as_deref(),
            Some("skspeed_normal_opt"),
            "the page's first stop"
        );
        assert_eq!(
            screen.input(1, Input::Back, &system),
            (Some(SystemSe::Focus), None)
        );
        assert_eq!(focused(&screen).as_deref(), Some("tab_text_opt"));
        screen.input(1, Input::Back, &system);
        screen.input(1, Input::Back, &system);
        assert_eq!(focused(&screen).as_deref(), Some(CLOSE));
        screen.input(2, Input::Back, &system);
        assert_eq!(focused(&screen).as_deref(), Some("autospeed_vol"));
        let value = config::int(&system, "AutoSpeed");
        let slide = |value: u32| {
            Some(Command::Slide {
                key: "AutoSpeed",
                value: value.to_string(),
            })
        };
        assert_eq!(
            screen.input(3, Input::Right, &system),
            (None, slide((value + 1).min(100)))
        );
        assert_eq!(
            screen.input(4, Input::Left, &system),
            (None, slide(value.saturating_sub(1)))
        );
        screen.input(5, Input::Forward, &system);
        assert_eq!(
            screen.input(6, Input::Right, &system),
            (Some(SystemSe::Focus), None)
        );
        assert_eq!(focused(&screen).as_deref(), Some("tab_game_opt"));
        assert_eq!(screen.state(&system, "tab_game_opt", 6).0, "off_focus");

        assert_eq!(screen.turned(true), Page::Sound);
        screen.input(7, Input::PagePrev, &system);
        assert_eq!(screen.page, Page::Game);
        assert!(screen.load(&mut Svg(false)).unwrap());
        assert_eq!(
            focused(&screen).as_deref(),
            Some("aspect_16_9_opt"),
            "L puts the focus on the new page's first stop"
        );
        screen.input(8, Input::Back, &system);
        screen.input(9, Input::PageNext, &system);
        assert_eq!(screen.page, Page::Text);
        assert_eq!(screen.state(&system, "tab_text_opt", 9).0, "on");
        assert_eq!(
            focused(&screen).as_deref(),
            Some("skspeed_normal_opt"),
            "R too, on a page already read"
        );
    }

    #[test]
    fn a_tab_switches_the_page_with_a_300_ms_crossfade() {
        let mut screen = ConfigScreen::new(Page::Text);
        assert!(screen.load(&mut Svg(false)).unwrap());
        assert_eq!(
            screen.input(1, centre(348.0, 0.0, 286.0, 68.0), &System::default()),
            (None, None)
        );
        assert_eq!(screen.switched, None);

        screen.input(1_000, centre(51.0, 0.0, 286.0, 68.0), &System::default());
        assert_eq!(screen.page, Page::Game);
        assert!(screen.checked(&System::default(), "tab_game_opt"));
        assert_eq!(screen.crossfade(1_000), (0.0, Some((Page::Text, 1.0))));
        assert_eq!(
            screen.crossfade(1_000 + CROSSFADE / 2),
            (0.5, Some((Page::Text, 0.5)))
        );
        assert_eq!(screen.crossfade(1_000 + CROSSFADE), (1.0, None));
        assert!(screen.load(&mut Svg(false)).unwrap(), "the new page loads");
    }

    #[test]
    fn the_window_mode_row_becomes_the_extra_branchs_switch() {
        let other = "<image id='cheffect_high_o' x='348' y='340' width='244' height='56' xlink:href='./screen_full_o.png' opacity='1'/>";
        let page = format!(
            "<image id='screen_window_n' x='100' y='220' width='240' height='60' xlink:href='./screen_window_n.png' opacity='1'/>{other}\
             <image id='screen_full_o' x='348' y='220' width='244' height='56' xlink:href='./screen_full_o.png' opacity='1' filter='url(#Add)'/>\
             <ui:button id='screen_full_opt' on='#screen_full_check_normal'/>"
        );
        assert_eq!(
            with_branch_switch(page),
            format!(
                "<image id='screen_window_n' x='100' y='220' width='240' height='60' xlink:href='./savecomment_yes_n.png' opacity='1'/>{other}\
                 <image id='screen_full_o' x='352' y='216' width='244' height='60' xlink:href='./savecomment_no_o.png' opacity='1' filter='url(#Add)'/>\
                 <ui:button id='branch_no_opt' on='#screen_full_check_normal'/>"
            )
        );
    }

    #[test]
    fn the_game_page_ends_with_the_18_plus_switch() {
        let system = System::default();
        let mut screen = ConfigScreen::new(Page::Game);
        assert!(screen.load(&mut Svg(false)).unwrap());
        assert!(screen.checked(&system, "adult_yes_opt"));
        assert!(!screen.checked(&system, "adult_no_opt"));

        let turned = |on| {
            (
                Some(SystemSe::Check),
                Some(Command::Switch(Switch::AdultScenes, on)),
            )
        };
        let no = centre(607.0, 649.0, 238.0, 55.0);
        assert_eq!(screen.input(1, no, &system), turned(false));
        let yes = centre(352.0, 649.0, 238.0, 55.0);
        assert_eq!(screen.input(2, yes, &system), turned(true));

        let stops: Vec<_> = screen
            .stops()
            .into_iter()
            .map(|key| screen.ids[key].clone())
            .collect();
        assert!(
            stops.ends_with(&["adult_yes_opt", "adult_no_opt", CLOSE].map(str::to_owned)),
            "{stops:?}"
        );
        screen.switches.adult_scenes = false;
        assert!(screen.checked(&system, "adult_no_opt"));
    }
}
