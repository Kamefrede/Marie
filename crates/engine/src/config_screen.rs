//! Config, `config/config.svg`: four tabs and a close button over one page SVG at a time.
//!
//! The facts are research/screens.md's "Config's items, keys and defaults" and "Config's handler".
//!
//! An option applies on its click and lands in the system file by the PC's key name. A tab click on another page
//! crossfades the two over 300 ms. A touch on a slider (`ui:scrollbar`) sets the step under it.

use gfx::Blend;
use saves::system::System;
use scene::screen::Paint;
use scene::text::Label;
use scene::{Content, Layer, Micros, Tween};

use crate::dialog::{self, Buttons, Dialog, KnobOver};
use crate::title_screen::layer;
use crate::{Input, Pad, Pictures, SystemSe, config};

pub const SVG: &str = "screen/config/config.svg";
/// A tab switch's `<effect class='overlap' time='0.3'>` (`0x57d2d0`).
pub const CROSSFADE: Micros = 300_000;
/// The frame and its pages sit at the page's origin.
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

    /// The page tab `id` (`tab_<page>_opt`) shows.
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

/// Option `id` (`<item>_<value>_opt`) as the Config item it sets and the value it stores.
fn option(id: &str) -> Option<(&'static str, &'static str)> {
    let item = id.strip_suffix("_opt")?;
    Some(match item {
        // The handler stores `high` as 1 (`0x57db92`, `0x57dbd2`).
        "cheffect_normal" => ("CharaEffectSkip", "FALSE"),
        "cheffect_high" => ("CharaEffectSkip", "TRUE"),
        "cgeffect_normal" => ("CGEffectSkip", "FALSE"),
        "cgeffect_high" => ("CGEffectSkip", "TRUE"),
        // Assumed: `normal` shows the window's animation, the default 1; its command map is unread.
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

/// The settings light's Config lacks, each a global flag of the script (`format::splice`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    /// The extra branch: on opens it.
    Branch,
    /// The 18+ scenes: off plays the all-ages version of each.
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

    /// Whether the script's flag is set while the switch is `on`, or the reverse.
    #[must_use]
    pub const fn flag_set(self, on: bool) -> bool {
        match self {
            Self::Branch => on,
            Self::AdultScenes => !on,
        }
    }

    /// The switch and the position option `id` sets.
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

/// Each [`Switch`]'s position.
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

/// The branch switch's options: the row's buttons as the game page names them, and as ours.
const BRANCH_OPTIONS: [(&str, &str); 2] = [
    ("screen_window_opt", "branch_yes_opt"),
    ("screen_full_opt", "branch_no_opt"),
];
/// The branch switch's label.
const BRANCH_LABEL: &str = "Bonus story branch";
/// The label's box in the page's units, its size and lean: its neighbours' cap height, baseline, left edge and slant.
const BRANCH_LABEL_BOX: [f32; 4] = [74.0, 160.0, 580.0, 209.0];
const LABEL_SIZE: u32 = 28;
const LABEL_SLANT: f32 = 0.2;
/// The game page's picture of every label, with nothing behind their letters.
const LABELS_PICTURE: &str = "./game_base.png";
/// That picture's place on the page and its width.
const LABELS_AT: [f32; 2] = [0.0, 100.0];
const LABELS_WIDTH: f32 = 1228.0;
/// The Window Mode label in it, in the page's units.
const OLD_LABEL_BOX: [f32; 4] = [70.0, 166.0, 300.0, 212.0];

/// The game page with its Window Mode row made the extra branch's switch: a Vita has one screen mode, and the row is
/// the one the Hint option of light's Android port would need. The buttons keep their place and take the art of the
/// Yes and No pairs beside them.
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

/// The 18+ scenes' switch: its label and the label's box, as [`BRANCH_LABEL_BOX`] sits over its row.
const ADULT_LABEL: &str = "18+ scenes";
const ADULT_LABEL_BOX: [f32; 4] = [670.0, 498.0, 1176.0, 547.0];
/// The voice page's heading, drawn whole with the page.
const VOICE_HEADING: &str = "./voice_text.png";
/// Where the switch's pills sit: the other pages' right column, over the boxes of the voice page's last row that have
/// no character.
const ADULT_PILLS: [(&str, &str, u32); 2] = [("adult_yes", "yes", 696), ("adult_no", "no", 944)];
const ADULT_PILLS_TOP: u32 = 558;

/// The voice page with the 18+ scenes' switch where its last row has no characters: no tab has a free row, and this
/// place moves nothing of light's.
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

/// A Yes or No pill as the game page's `savecomment` row draws one: option `<id>_opt`, its states and its art.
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

/// The label of our own switch on the page whose picture `href` is.
fn label_beside(href: &str, opacity: f32) -> Option<Layer> {
    match href {
        LABELS_PICTURE => Some(switch_label(BRANCH_LABEL, BRANCH_LABEL_BOX, opacity)),
        VOICE_HEADING => Some(switch_label(ADULT_LABEL, ADULT_LABEL_BOX, opacity)),
        _ => None,
    }
}

/// The game page's labels without the Window Mode one.
fn without_old_label(mut picture: Layer) -> Layer {
    if let Content::Picture(tiles) = picture.content {
        let [left, top, right, bottom] = OLD_LABEL_BOX;
        let [x, y] = LABELS_AT;
        // A picture's scale takes its pixels to parts of its width, on both axes.
        let pixels = |units: f32, scale: f32| units / LABELS_WIDTH / scale;
        let [scale_x, scale_y] = picture.scale;
        picture.content = Content::Holed {
            tiles,
            hole: [
                pixels(left - x, scale_x),
                pixels(top - y, scale_y),
                pixels(right - x, scale_x),
                pixels(bottom - y, scale_y),
            ],
        };
    }
    picture
}

/// A switch's label at `opacity`, in `area` of the page's units.
fn switch_label(text: &str, area: [f32; 4], opacity: f32) -> Layer {
    // The page's root scales its units by 0.8.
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

/// The voice page's checkbox `id` (`chara<nn>_chk`) as its item: on unless the player turned it off.
fn chara(id: &str) -> Option<&'static str> {
    let number: usize = id
        .strip_prefix("chara")?
        .strip_suffix("_chk")?
        .parse()
        .ok()?;
    config::CHARAS.get(number.checked_sub(1)?).copied()
}

/// Whether `id` is a sound page speaker the PC leaves inert: reader-12's `box` run hovered and clicked the voice and env
/// speakers at their centres and got no `mouseover` and no sound, while the movie speaker beside them took both. The
/// exe binds both ids (`0x581d27`) and their test files exist; why they take no pointer is unread.
fn inert(id: &str) -> bool {
    matches!(id, "playvoice_chk" | "playenv_chk")
}

/// Whether `id` is an option of Display Aspect Ratio: a Vita has no window to reshape, so its reader cannot take one.
fn aspect(id: &str) -> bool {
    matches!(id, "aspect_16_9_opt" | "aspect_4_3_opt")
}

/// Whether `id` is a voice page box with no character: the PC does not draw it.
fn no_character(id: &str) -> bool {
    id.starts_with("chara") && id.ends_with("_chk") && chara(id).is_none()
}

/// The Config item slider `id` (`<item>_vol`) sets.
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

/// The sound page's speaker buttons, each playing its lane's test (`0x580040`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speaker {
    /// `SeTest`.
    Se,
    /// Sound 0, `ok`: the button never stays on.
    SystemSe,
    /// `preview.webm` in the page's preview.
    Movie,
}

impl Speaker {
    /// The speaker button `id` (`play<lane>_chk`).
    fn of(id: &str) -> Option<Self> {
        Some(match id.strip_prefix("play")?.strip_suffix("_chk")? {
            "se" => Self::Se,
            "systemse" => Self::SystemSe,
            "movie" => Self::Movie,
            _ => return None,
        })
    }
}

/// The sound page's movie preview below `data/`: `malie.ini [CONFIG]`'s movie test.
pub const PREVIEW: &str = "screen/config/preview.webm";
/// Config's close fade.
///
/// `hideFrame` and the dialogs' 300 ms close (`0x63f860`), then `App_EndModal` destroys the screen,
/// and the preview's sound with it (reader-16 `prev3`: `cancel` +17 ms, the picture's last frame +53, the sound's stop
/// +342; reader-13: 323).
pub const CLOSE_FADE: Micros = 300_000;
/// The preview's box on the display, in pixels.
///
/// `sound#moviepreview`'s 192x109 SVG px at the page's 0.8 scale, times
/// [`crate::dialog::SCALE`] (960/1024), rounded up to whole pixels. The movie is stretched to it, as the `<m:movie>`
/// element the exe writes gives the rect's width and height (`0x723390`).
pub const PREVIEW_BOX: (u16, u16) = (144, 82);
/// Where the preview plays (`0x580098` finds `sound#moviepreview` and places the movie on its rect).
const PREVIEW_RECT: &str = "moviepreview";
/// The movie speaker: on while the preview plays (`0x637910(..., id, 1)`).
const MOVIE_SPEAKER: &str = "playmovie_chk";

/// Black over the whole display.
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
    }
}

/// What an input asks of the screen's caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Config item `key` takes `value` now.
    Set {
        key: &'static str,
        value: &'static str,
    },
    /// One of our own switches turns on or off now.
    Switch(Switch, bool),
    /// A voice page item turns over now.
    Toggle {
        key: &'static str,
    },
    /// A slider's item takes `value` now.
    Slide {
        key: &'static str,
        value: String,
    },
    /// A speaker button's press: it stops the test playing, and starts its own unless it was that one.
    Test(Speaker),
    Close,
}

pub struct ConfigScreen {
    pub page: Page,
    pad: Pad,
    /// The page shown before the last tab switch and when the switch started: the two crossfade from there.
    pub switched: Option<(Page, Micros)>,
    /// The switch waits for the new page's first whole frame: its crossfade starts there.
    fade_waits: bool,
    /// The switch's new page has just drawn its first whole frame: the button under the pointer arrives again.
    page_live: bool,
    frame: Option<Dialog>,
    /// Each page as it loads, kept while the screen is open.
    pages: Vec<(Page, Dialog)>,
    /// Every button id read so far, the frame's and each loaded page's: [`Self::buttons`] keys by place here.
    ids: Vec<String>,
    /// The focus and the pointer, by place in `ids`.
    buttons: Buttons<usize>,
    /// The layers last drawn, so their pictures stay resident while the screen is open.
    drawn: Vec<Layer>,
    /// What failed to load, reported once each.
    reported: Vec<String>,
    /// The pointer is down: its lift ends what the press began rather than pressing again.
    held: bool,
    /// A drag of a slider's knob: its id, the press's display x and the value then.
    drag: Option<(String, f32, f32)>,
    /// A press held on a slider's track: its id, the pointer's display x, the side it steps toward, and when it steps next.
    held_step: Option<(String, f32, bool, Micros)>,
    /// The pointer's last display point.
    pointer: Option<[f32; 2]>,
    /// The slider whose knob the pointer stands on.
    knob_over: KnobOver<String>,
    /// The preview's movie once resident: asked for from the sound page's first draw, kept while the screen is open.
    preview: Option<Box<Layer>>,
    /// When the preview started; none while it does not play.
    preview_start: Option<Micros>,
    /// Our own switches, as the caller last read the script's flags.
    pub switches: Switches,
}

/// A held track steps again this long after the press (`ScrollBar3D`'s timer, `0x66a52a`)...
const REPEAT_FIRST: Micros = 500_000;
/// ...then this often while held (`0x66ad77`).
const REPEAT_NEXT: Micros = 100_000;

impl ConfigScreen {
    /// Every place a tap takes: an id and its hit box in display pixels.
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
    pub fn new(page: Page, pad: Pad) -> Self {
        Self {
            page,
            pad,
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

    /// Whether the preview plays.
    #[must_use]
    pub const fn previewing(&self) -> bool {
        self.preview_start.is_some()
    }

    /// The preview's movie, held resident while the screen is open so a press starts it on its frame.
    #[must_use]
    pub fn preview(&self) -> Option<&Layer> {
        self.preview.as_deref()
    }

    /// Starts the preview at `time`, once, from its first frame; false while its movie is not resident.
    pub const fn start_preview(&mut self, time: Micros) -> bool {
        if self.preview.is_none() {
            return false;
        }
        self.preview_start = Some(time);
        true
    }

    /// Stops the preview at once, with no fade (`0x581ab0`); true when it played.
    pub const fn stop_preview(&mut self) -> bool {
        self.preview_start.take().is_some()
    }

    /// Stops the preview once its movie has played to its end at `time`, as the frame update runs the second press's
    /// stop (`0x57fa40` calls `0x581580`); true when it ends now.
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

    /// The preview playing since `start`, placed on the sound page's `moviepreview` rect.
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

    /// Reads the frame and the page on show; true once both are read, false while either is still loading.
    ///
    /// # Errors
    /// A file failed to load or to parse.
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
        let loaded = match self.page {
            Page::Game => Dialog::load_edited(pictures, &svg, with_branch_switch)?,
            Page::Voice => Dialog::load_edited(pictures, &svg, with_adult_switch)?,
            Page::Text | Page::Sound => Dialog::load(pictures, &svg)?,
        };
        let Some(page) = loaded else {
            return Ok(false);
        };
        self.pages.push((self.page, page));
        self.know_ids(self.page);
        // The PC opens with the focus on the first page's first stop: dialog-19 frame 3743 draws `screen_window_o`, now the switch's Yes.
        if self.buttons.focus().is_none() {
            self.focus_first(0);
        }
        Ok(true)
    }

    /// Whether option `id` is greyed: it takes no focus and no pointer.
    fn greyed(&self, id: &str) -> bool {
        self.pad == Pad::Vita && aspect(id)
    }

    /// Whether `id` takes the focus and the pointer: not a greyed option, nor a box that is not drawn.
    fn takes_input(&self, id: &str) -> bool {
        !self.greyed(id) && !no_character(id)
    }

    /// The opacity `button`'s picture is drawn at, over its own.
    fn shade(&self, button: Option<&str>) -> f32 {
        if button.is_some_and(|id| self.greyed(id)) {
            title::DISABLED
        } else {
            1.0
        }
    }

    /// Puts the focus on the page's first stop; on none while the page still loads, so its load puts it there.
    fn focus_first(&mut self, time: Micros) {
        let first = self
            .dialog(self.page)
            .and_then(|page| page.tab_stops().find(|id| self.takes_input(id)));
        let focus = first.and_then(|id| self.key(id));
        self.buttons.set(time, focus, self.buttons.over());
    }

    /// Adds the frame's and page `page`'s button ids to `ids`, each at rest.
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

    /// The pad's stops in file order: the frame's tabs, the page's stops, then close.
    fn stops(&self) -> Vec<usize> {
        let frame = self.frame.iter().flat_map(Dialog::tab_stops);
        let page = self
            .dialog(self.page)
            .into_iter()
            .flat_map(Dialog::tab_stops);
        frame
            .filter(|id| *id != CLOSE)
            .chain(page.filter(|id| self.takes_input(id)))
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

    /// The alphas of the page on show and of the page it replaces at `time`: linear over [`CROSSFADE`].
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

    /// Whether option `id` is on: a tab when its page is on show, an item's option when it is the value the item holds in
    /// `system`. Its `on` states show.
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

    /// The ids under display point `x`, `y`: the frame's buttons, then the page's.
    fn hit(&self, x: f32, y: f32) -> Option<String> {
        let frame = self.frame.as_ref()?;
        let page = self.dialog(self.page);
        frame
            .hits(ORIGIN, x, y)
            .chain(page.into_iter().flat_map(|page| page.hits(ORIGIN, x, y)))
            .find(|&id| !inert(id) && self.takes_input(id))
            .map(str::to_owned)
    }

    /// Takes one input at `time`, the items' values in `system`: the sound it plays and what it asks of the caller.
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
                // reader-13 `hover` run: `mouseover` on each arrival at a tab (the lit one too), the close, an option
                // (on or off), a character's box and a speaker that takes the pointer. A slider sounds on its knob
                // alone (`Self::knob`).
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
                // L and R are ours, the PC has none: the focus goes to the new page's first stop, as when Config
                // opens. On the PC a page's turn leaves the focus on nothing of the new page.
                self.focus_first(time);
                return pressed;
            }
            Input::Tap { x, y } => {
                self.drag = None;
                self.held_step = None;
                let held = std::mem::take(&mut self.held);
                let id = self.hit(x, y);
                // The PC moves the focus to the button clicked: dialog-19 frames 4392, 5647, 9879 draw the clicked
                // tab's `_o`.
                if let Some(key) = id.as_deref().and_then(|id| self.key(id)) {
                    self.buttons.set(time, Some(key), self.buttons.over());
                }
                if let Some(slider) = id.as_deref().filter(|id| slider(id).is_some()) {
                    // The press did the slider's work; a lift with no press before is a press and its lift.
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

    /// `mouseover` once a tab switch's new page draws its first whole frame, when the pointer stands on a button but
    /// a slider. reader-13 `hover` run: each switch's `page`, then `mouseover` 1 to 3 frames later (82 to 371 ms, so
    /// not the 300 ms crossfade's end) with the pointer still on the tab. A touch leaves no button under the pointer.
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

    /// Whether the pointer now stands on a slider's knob at its value in `system`, the input and the held track's
    /// steps applied: `mouseover` when it just arrived, by the pointer, a track click or a drag.
    pub fn knob(&mut self, time: Micros, system: &System) -> Option<SystemSe> {
        let [x, y] = self.pointer?;
        let on = self.hit(x, y).filter(|id| self.on_knob(system, id, x));
        self.knob_over
            .update(time, on, self.drag.is_some())
            .then_some(SystemSe::Mouseover)
    }

    /// Whether display x `x` falls on slider `id`'s knob at its value in `system`.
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

    /// Moves the focus one stop; the focus sound when it moved.
    fn step(&mut self, time: Micros, forward: bool) -> Option<SystemSe> {
        let stops = self.stops();
        self.buttons
            .step(time, &stops, forward)
            .then_some(SystemSe::Focus)
    }

    /// The focused slider one line up or down from its value in `system`; `None` when no slider has the focus.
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

    /// The page L (`up` false) or R turns to from the one on show, wrapping as the tabs sit.
    fn turned(&self, up: bool) -> Page {
        let at = Page::ALL
            .iter()
            .position(|(page, _)| *page == self.page)
            .unwrap_or(0);
        let count = Page::ALL.len();
        let next = if up { at + 1 } else { at + count - 1 } % count;
        Page::ALL[next].0
    }

    /// The layers last drawn: [`crate::Engine::textures`] keeps their pictures resident.
    #[must_use]
    pub fn drawn(&self) -> &[Layer] {
        &self.drawn
    }

    /// Loads what `time` shows and returns, over a black base, the whole frame, then the page (the page replaced
    /// crossfading under it), each option in the state `system` gives it. Failures join `missing` once.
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
        // The PC's draw list (dialog-19's run, all four pages): the whole frame, its close and tabs included, then the
        // page over it.
        let groups = std::iter::once((frame_dialog, frame_placed.iter().collect::<Vec<_>>(), 1.0))
            .chain(
                pages
                    .iter()
                    .map(|(dialog, placed, alpha)| (*dialog, placed.iter().collect(), *alpha)),
            );
        // The screen's black base, as the Save screen has: no story shows at the page's edges.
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
                let shade = self.shade(placed.button);
                let labels = href == LABELS_PICTURE;
                match pictures.screen_picture(&dialog.picture(href)) {
                    Ok(Some(picture)) => {
                        let picture = if labels {
                            without_old_label(picture)
                        } else {
                            picture
                        };
                        let opacity = placed.opacity * shade * alpha;
                        layers.push(layer(
                            placed,
                            placed.rect,
                            Tween::constant(opacity),
                            picture,
                        ));
                        layers.extend(label_beside(href, opacity));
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
        // The movie joins `moviepreview`'s own parent (`0x623b90`), so it draws over the page.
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
        // A page whose pictures are still loading is never half-shown: the last whole frame stays.
        if loading && !self.drawn.is_empty() {
            return self.drawn.clone();
        }
        self.page_live = std::mem::take(&mut self.fade_waits);
        self.drawn.clone_from(&layers);
        layers
    }

    /// Button `id`'s state name at `time`, `on` when it is checked, its focus and the pointer added as the SVG names
    /// them, with the seconds since it entered that state: its animates run from there.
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

    /// A press at display x `x` on slider `id`, as the PC's `ScrollBar3D` takes a down (`0x66a940`): on the knob it
    /// starts a drag; on the track it steps the value one `page` toward the pointer (track parts 4 and 5 notify codes 3
    /// and 2, which `SVGScrollBar`'s handler `0x679b10` turns into the value less or plus `page`; an arrow part's codes 1
    /// and 0 move it by 1, and this Config draws no arrows). A held track steps again by [`ConfigScreen::repeat`].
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

    /// The held track's next step at `time`, as the PC's timer (`0x66ad10`) steps again while the pointer is still on
    /// the side of the knob it went down on; none once the knob has reached the pointer.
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

    /// The drag's slider at display x `x`: its item set as it moves, nothing while the value stands.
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
            // The handler's sound 1 (`0x57f7b5`), CANCEL in the exe's table.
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
            // reader-13 `hover` run: each switch played `page` 11-77 ms after the click (4 of 4); the lit tab's click
            // played nothing.
            return (Some(SystemSe::Page), None);
        }
        if let Some(speaker) = Speaker::of(id) {
            // No click sound of its own besides the test (`0x580082`-`0x580261`).
            return (None, Some(Command::Test(speaker)));
        }
        if let Some(key) = chara(id) {
            // The handler flips the character's flag, then plays sound 6, `check` (`0x57d42e`-`0x57d538`).
            return (Some(SystemSe::Check), Some(Command::Toggle { key }));
        }
        if let Some((switch, on)) = Switch::of(id) {
            return (Some(SystemSe::Check), Some(Command::Switch(switch, on)));
        }
        let Some((key, value)) = option(id) else {
            return (None, None);
        };
        // The handler's sound 6 (`0x6262a0(6)`), CHECK in the exe's table.
        (Some(SystemSe::Check), Some(Command::Set { key, value }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame with its close button and two tabs, and a text page with one option pair, under the root's scale.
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
                "screen/config/voice.svg" => {
                    "<ui:button id='chara22_chk' tabstop='true' x='447' y='495' width='121' height='151' off='#a'/>
                    <ui:button id='chara24_chk' tabstop='true' x='711' y='495' width='121' height='151' off='#a'/>"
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

    /// The fill shades a draw shows in order: 0 the base, 1 the frame's background, 2 the page, 3 a button.
    fn shades(layers: &[Layer]) -> Vec<u8> {
        layers
            .iter()
            .filter_map(|layer| match layer.content {
                Content::Fill { colour, .. } => Some(colour[0]),
                _ => None,
            })
            .collect()
    }

    /// The PC's order: black, the whole frame with its tabs and close, then the page; a page still loading keeps the
    /// last whole frame.
    #[test]
    fn the_page_draws_over_the_whole_frame_over_black() {
        let mut screen = ConfigScreen::new(Page::Text, Pad::Pc);
        let system = System::default();
        let mut missing = Vec::new();
        let layers = screen.draw(0, 0, &system, &mut Svg(false), &mut missing);
        // The slider's knob draws once, in the page, at its value, and never at the page's corner.
        assert_eq!(shades(&layers), [0, 1, 3, 3, 3, 2, 3, 3, 3, 3]);
        assert!(missing.is_empty(), "{missing:?}");

        screen.input(1, centre(51.0, 0.0, 286.0, 68.0), &System::default());
        let loading = screen.draw(1, CROSSFADE * 2, &system, &mut Svg(true), &mut missing);
        assert_eq!(shades(&loading), shades(&layers));
    }

    /// Every option pair shows its item's value on: the game page's at their defaults, the voice page's boxes on until
    /// a click turns one off.
    #[test]
    fn the_game_and_voice_pages_show_their_values() {
        let mut system = System::default();
        let screen = ConfigScreen::new(Page::Game, Pad::Pc);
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

        let mut screen = ConfigScreen::new(Page::Text, Pad::Pc);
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

    /// A page still loading holds the last frame, and its crossfade starts on its own first whole frame.
    #[test]
    fn a_crossfade_starts_on_the_new_pages_first_whole_frame() {
        let mut screen = ConfigScreen::new(Page::Text, Pad::Pc);
        let system = System::default();
        let mut missing = Vec::new();
        screen.draw(0, 0, &system, &mut Svg(false), &mut missing);
        screen.input(1_000, centre(51.0, 0.0, 286.0, 68.0), &System::default());
        screen.draw(1, 500_000, &system, &mut Svg(true), &mut missing);
        screen.draw(2, 900_000, &system, &mut Svg(false), &mut missing);
        assert_eq!(screen.crossfade(900_000), (0.0, Some((Page::Text, 1.0))));
        assert_eq!(screen.crossfade(900_000 + CROSSFADE), (1.0, None));
    }

    /// The display point at the centre of a box at 1280x720 point `x`, `y`, `width` by `height`.
    fn centre(x: f32, y: f32, width: f32, height: f32) -> Input {
        let [x, y] = crate::dialog::to_display([(x + width / 2.0) * 0.8, (y + height / 2.0) * 0.8]);
        Input::Tap { x, y }
    }

    /// An option click sets its item at once with `check`; the item reads back on; close and Escape close.
    #[test]
    fn an_option_applies_on_its_click_and_close_closes() {
        let mut screen = ConfigScreen::new(Page::Text, Pad::Pc);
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

    /// The Vita's reader passes Display Aspect Ratio by: the focus, a stylus and a tap go nowhere on it, it draws at
    /// half its alpha, and a stored value stands. On the PC's keys the row works.
    #[test]
    fn the_vita_greys_the_aspect_row_and_the_desktop_keeps_it() {
        let mut system = System::default();
        config::set(&mut system, "AspectRatio", "4:3".to_owned());
        let focused = |screen: &ConfigScreen| {
            let id = screen.buttons.focus().and_then(|key| screen.ids.get(key));
            id.cloned().unwrap_or_default()
        };
        let tap = || centre(696.0, 221.0, 238.0, 55.0);
        let drawn = |pad| {
            let mut screen = ConfigScreen::new(Page::Game, pad);
            let mut missing = Vec::new();
            let layers = screen.draw(0, 0, &system, &mut Svg(false), &mut missing);
            assert!(missing.is_empty(), "{missing:?}");
            let page = &layers[layers.len() - 3..];
            let alphas = page
                .iter()
                .map(|layer| layer.opacity.to)
                .collect::<Vec<_>>();
            (screen, alphas)
        };

        let (mut vita, alphas) = drawn(Pad::Vita);
        assert_eq!(alphas, [0.5, 0.5, 1.0]);
        assert_eq!(focused(&vita), "voicecut_yes_opt");
        for forward in [Input::Right, Input::Left] {
            for _ in 0..8 {
                vita.input(1, forward, &system);
                assert!(!aspect(&focused(&vita)), "{}", focused(&vita));
            }
        }
        let focus = focused(&vita);
        assert_eq!(vita.input(2, tap(), &system), (None, None));
        assert_eq!(focused(&vita), focus);
        assert!(vita.checked(&system, "aspect_4_3_opt"));

        let (mut desktop, alphas) = drawn(Pad::Pc);
        assert_eq!(alphas, [1.0, 1.0, 1.0]);
        assert_eq!(focused(&desktop), "aspect_16_9_opt");
        let set = Command::Set {
            key: "AspectRatio",
            value: "16:9",
        };
        assert_eq!(
            desktop.input(1, tap(), &system),
            (Some(SystemSe::Check), Some(set))
        );
    }

    /// A press held on a slider's track steps again 500 ms after it, then every 100 ms, as the PC's timer does, until the
    /// knob reaches the pointer; the lift stops it.
    #[test]
    fn a_held_track_steps_again_after_500_ms_then_every_100_ms() {
        let mut screen = ConfigScreen::new(Page::Text, Pad::Pc);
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

    /// A slider takes a touch as the PC's takes the mouse: a press on the track steps a page toward it, a press on the
    /// knob drags it with the press's offset kept and its item set as it moves, and the lift does no more.
    #[test]
    fn a_slider_steps_on_its_track_and_its_knob_follows_a_drag() {
        let mut screen = ConfigScreen::new(Page::Text, Pad::Pc);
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

        // The knob at 50 is centred at 346.5 (dialog-19 `config-knobs.txt`); its travel is 493 less 29.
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

    /// A slider's knob takes `slider-over` with `mouseover` when the pointer arrives on it or a track click brings it
    /// under the pointer, not on the track around it; a focused slider's knob shows `slider-focus` (`sound.svg`,
    /// `text.svg`).
    #[test]
    fn a_knob_shows_its_over_state_under_the_pointer_and_its_focus_state_focused() {
        let mut screen = ConfigScreen::new(Page::Text, Pad::Pc);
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
        // The knob at 50 is centred at 346.5, 29 wide.
        assert_eq!(
            hover(&mut screen, &system, 10, 346.5),
            Some(SystemSe::Mouseover)
        );
        assert_eq!(hover(&mut screen, &system, 20, 350.0), None, "once");
        assert_eq!(knob(&screen, &system, 100_010), ("slider-over", 0.1));
        assert_eq!(hover(&mut screen, &system, 30, 300.0), None);
        assert_eq!(knob(&screen, &system, 30).0, "slider-normal", "left");

        // At 60 the knob is centred at 392.5: a click at 390 pages it under the pointer.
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

    /// The pad steps the focus over the tabs, the page's stops and close in file order; Left and Right move a focused
    /// slider by a line and step the focus elsewhere; L and R turn the tabs.
    #[test]
    fn the_pad_steps_the_focus_moves_a_focused_slider_and_turns_the_tabs() {
        let system = System::default();
        let mut screen = ConfigScreen::new(Page::Text, Pad::Pc);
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

    /// A tab on another page switches to it and the two pages crossfade linearly over 300 ms; the tab on show does
    /// nothing.
    #[test]
    fn a_tab_switches_the_page_with_a_300_ms_crossfade() {
        let mut screen = ConfigScreen::new(Page::Text, Pad::Pc);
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

    /// The Window Mode row takes the switch's ids and the Yes and No pills, a hover's glow where the pill's own row has
    /// it, and leaves a row that shares the old glow alone.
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

    /// The voice page's switch stands over boxes with no character: its pills take the touch and the pad there, on by
    /// default, and the boxes under them take neither.
    #[test]
    fn the_voice_page_holds_the_18_plus_switch_where_it_has_no_characters() {
        let system = System::default();
        let mut screen = ConfigScreen::new(Page::Voice, Pad::Vita);
        assert!(screen.load(&mut Svg(false)).unwrap());
        assert!(screen.checked(&system, "adult_yes_opt"));
        assert!(!screen.checked(&system, "adult_no_opt"));

        let off = (
            Some(SystemSe::Check),
            Some(Command::Switch(Switch::AdultScenes, false)),
        );
        assert_eq!(
            screen.input(1, centre(947.0, 559.0, 238.0, 55.0), &system),
            off
        );
        let on = (
            Some(SystemSe::Check),
            Some(Command::Switch(Switch::AdultScenes, true)),
        );
        assert_eq!(
            screen.input(2, centre(711.0, 559.0, 121.0, 55.0), &system),
            on,
            "a touch over box 24"
        );
        assert_eq!(
            screen.input(3, centre(711.0, 497.0, 121.0, 20.0), &system),
            (None, None),
            "box 24 beside the pills"
        );

        screen.focus_first(4);
        for _ in 0..2 {
            screen.input(5, Input::Forward, &system);
        }
        assert_eq!(screen.input(6, Input::Confirm, &system), off, "by the pad");
        screen.switches.adult_scenes = false;
        assert!(screen.checked(&system, "adult_no_opt"));
    }
}
