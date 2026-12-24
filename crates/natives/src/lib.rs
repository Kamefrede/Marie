//! The script's natives: `tag` strings and `FrameLayer_SendMessage` codes become [`Command`]s for the scene, and the
//! waits the frame step resumes. Every native call and `tag` is traced. Tags and messages the scene does not take yet
//! are counted in [`Natives::unknown`], never dropped silently.

mod tag;

use std::collections::{BTreeMap, BTreeSet};

use format::exec::{Exec, Function};
use trace::{Arg, Event, Sink};
use vm::{DATA_BASE, Outcome};

/// Message codes the script's helpers send through `FrameLayer_SendMessage` (`_ms_page`, `_ms_pause`, `MALIE_WAIT`).
const MESSAGE_PAGE: u32 = 220;
const MESSAGE_PAUSE: u32 = 221;
const MESSAGE_WAIT: u32 = 106;
/// `_ms_message` appends a message to the window's page; `_ms_clear` empties the page.
const MESSAGE_APPEND: u32 = 224;
const MESSAGE_CLEAR: u32 = 222;
/// `_ms_out`: the window reveals the page's next segment, up to its next click pause (`0x61f0d0`, `0x522884`).
const MESSAGE_OUT: u32 = 223;
/// The voice line for the segment about to be typed: the PC plays it on this message (`0x64d6d0`), not on the
/// `07 08` name in the text.
const MESSAGE_VOICE: u32 = 142;
/// Music track `n` (`bgm/NN`) starts unless it is already playing, and the music fades out over a time in ms
/// (`0x64d8b0`, `0x64d8e0`).
const MESSAGE_MUSIC: u32 = 140;
/// The speaker of the coming message, kept for the page's backlog entry (`0x652fa0` into `0x88fa10`).
const MESSAGE_SPEAKER: u32 = 172;
const MESSAGE_MUSIC_STOP: u32 = 141;
/// Sound effect `n` (`se/NN`) plays on the `<se>` channel, looping when message 182 set the channel's loop word
/// (`0x64d6a0`, `0x626c90`); the effect it replaces fades out over [`EFFECT_CUT_MS`].
const MESSAGE_EFFECT: u32 = 143;
/// The `<se>` channel's loop word (`0x64d830` -> `0x626d50`): 0 also stops the effect at once.
const MESSAGE_EFFECT_LOOP: u32 = 182;
/// The PC's play call (`0x6277d0`) fades what the channel plays over 300 ms as the next file starts.
const EFFECT_CUT_MS: u32 = 300;
/// A `<cg>`'s transition time without a `time` or with a blank one: the PC's `<cg>` handler (`0x64c390`) and the
/// overlap's init (`0x5469d0`) read `time` through `0x64e610` with 1.0 s as its default.
const CG_DEFAULT_MS: u32 = 1000;
/// A `<charclear>`'s fade without `tm` or `time`: 0.5 s (`0x65ee0e`), as choice-4's one `<charclear>` faded.
const CHARCLEAR_DEFAULT_MS: u32 = 500;
/// The text block's position in the window, a numpad-style argument the PC maps to a flags byte through the table at
/// `0x65ffa0` (message-text-9).
const MESSAGE_ALIGN: u32 = 173;
/// The choice messages: open, one option each, show. An option word carries `OPTION_ENABLED` when it can be picked.
const MESSAGE_CHOICE_OPEN: u32 = 115;
const MESSAGE_CHOICE_OPTION: u32 = 116;
const MESSAGE_CHOICE_SHOW: u32 = 117;
/// `main@title` sends 157 before it reads `System_GetResult`; `MALIE_END` sends 1000 at a scenario's end and never
/// returns (research/title-flow.md).
const MESSAGE_TITLE_POINT: u32 = 157;
const MESSAGE_SCENARIO_END: u32 = 1000;
/// `MALIE_LABLE`: the script enters a label, its name's `VM_DATA` offset in the fourth argument (`0x64affc` -> `0x6202e0`).
const MESSAGE_LABEL: u32 = 250;
const OPTION_ENABLED: u32 = 0x1_0000;
/// `MALIE_MOVIE`: a full-screen movie the script waits for. The message carries the bare movie name; the PC runs it as
/// a `<movie src>` tag, which it expands into tags of its own (movies-fix report, recorder-19 seq 3390-3574).
const MESSAGE_MOVIE: u32 = 240;
/// `MALIE_CGFILTER` and `MALIE_CHARFILTER`: the filter string for the `<cg>` picture or the characters
/// (research/picture-filters.md).
const MESSAGE_CG_FILTER: u32 = 190;
const MESSAGE_CHAR_FILTER: u32 = 191;
/// A tag built a piece at a time and run as if the script had written it: 230 names it (`0x623590`), 231 adds an
/// attribute (`0x623420`), 232 runs it through the tag switch (`0x64bab0`). The script builds only `<novel enable>`.
const MESSAGE_TAG_NAME: u32 = 230;
const MESSAGE_TAG_ATTRIBUTE: u32 = 231;
const MESSAGE_TAG_RUN: u32 = 232;
/// The text speed override (`0x660090`): a first argument above 0 types the text at the second's ms per glyph, 0
/// goes back to the player's speed (`0x65f8a0`).
const MESSAGE_TEXT_SPEED: u32 = 104;
/// The text's font size (`0x660050`): above 0 that `FontSize`, 0 the configured one.
const MESSAGE_FONT_SIZE: u32 = 105;

/// Messages 158 to 161 name a character (its `<char na>`), a slot, an accel and a time in ms for message 162, which
/// slides the character to the slot (`0x65d850`, proc of the `chara` layer class `MALIESYSTEM_CHARA`).
const MESSAGE_SLIDE_CHARACTER: u32 = 158;
const MESSAGE_SLIDE_SLOT: u32 = 159;
const MESSAGE_SLIDE_ACCEL: u32 = 160;
const MESSAGE_SLIDE_TIME: u32 = 161;
const MESSAGE_SLIDE_RUN: u32 = 162;
/// The slot table (`0x7bd488`, filled at `0x65e430`) a `<char pl>` and message 162 place characters by: three groups of
/// five slots, each slot's page x and draw depth.
const SLOT_X: [i16; 5] = [-400, 200, 400, 600, 1200];
const SLOT_Z: [i16; 5] = [6, 2, 0, 4, 8];
const SLOTS: u32 = 15;
/// Every slot's y: the configured `ScreenHeight` (`0x517320`'s second word, `0x61e950`) plus the table's 0. The PC's
/// `<char pl='c'>` stands at `400 600 0` (choice-4 run 1, the `<layerclear parent='chara'>` a charclear expands into).
const SLOT_Y: i16 = 600;
/// The page x a character stands at without a place.
const CHARA_CENTRE: f32 = 400.0;

/// Messages 104 and 105: an argument of 0 or none hands the text back to the player's speed or the configured size.
fn text_style(code: u32, rest: &[u32]) -> Command {
    let first = rest.first().copied().filter(|&first| first != 0);
    if code == MESSAGE_FONT_SIZE {
        return Command::FontSize { size: first };
    }
    Command::TextSpeed {
        ms: first.map(|_| rest.get(1).copied().unwrap_or(0)),
    }
}

/// `<layerwait>`: with an `id`, for that layer alone (`0x65a160`).
fn layer_wait(attrs: &[(&str, &str)]) -> Wait {
    let Some(id) = tag::attr(attrs, "id").filter(|id| !id.is_empty()) else {
        return Wait::Layers;
    };
    Wait::Layer {
        parent: tag::attr(attrs, "parent").map(str::to_owned),
        id: id.to_owned(),
    }
}

fn align_flags(position: u32) -> Option<u8> {
    const FLAGS: [u8; 10] = [0x00, 0x10, 0x20, 0x01, 0x11, 0x21, 0x02, 0x12, 0x00, 0x22];
    FLAGS.get(usize::try_from(position).ok()?).copied()
}

/// An `<imgblk>` block's edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageBlock {
    /// `<imgblk>`: once the characters' fades and moves end (the PC's `<layerwait parent='chara'>`), the screen is
    /// captured and held over every change up to the block's end (`0x64c980` -> `0x64e650`, message `0x464`).
    Open,
    /// `</imgblk>`: the held capture fades out over the block's changes in `ms` (`0x51b890`, message `0x465`), and the
    /// script waits for it.
    End { ms: u32 },
}

/// What the VM waits for when a native yields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wait {
    /// The reader's advance.
    Key,
    /// A scripted duration in milliseconds.
    Time(u32),
    /// A system dialog, by id.
    Dialog(u32),
    /// A choice the picks do not answer, or answer with an option that cannot be picked: the script holds until
    /// [`Natives::answer`].
    Unanswered,
    /// The picture change just commanded, until its transition ends. The PC blocks the script inside `<cg>` for
    /// at least the transition's `time` (research/cg-blocking.md).
    Transition,
    /// `<layerwait>`: until every running layer and character tween ends.
    Layers,
    /// `<layerwait id>`: until story layer `id` under `parent` ends its tweens; at once when no such layer stands. The PC
    /// (`0x65a160`) finds the layer by name in `parent`'s container (`0x658a30`) and sleeps to its last tween's end
    /// (`0x65b920`), none of the others'.
    Layer { parent: Option<String>, id: String },
    /// `main@title`'s message 157, just before the `System_GetResult` a scenario's end resumes at.
    TitlePoint,
    /// `MALIE_END`'s message 1000: the scenario is over and the script continues at the title point.
    ScenarioEnd,
    /// `<layerwait type=movie>`: until the full-screen movie ends or the reader skips it, then
    /// [`Natives::end_movie`].
    Movie,
    /// `<ef>`: until the effect it started ends; the PC's next native comes 1.015-1.03 s after the tag (ef-12 run 1).
    Effect,
}

/// A scene change a native asked for. Durations are in milliseconds.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// `<cg>`: the whole screen changes to picture `src` through `mask` (none: an even fade) over `ms`. `src`
    /// `black` is the solid black screen.
    Cg {
        src: String,
        mask: Option<String>,
        ms: u32,
        /// `msg-hide` (default true): the message window hides before the transition, which waits for the hide's fade.
        hide: bool,
        /// `wipe='shade'`: the old screen blurs as it fades (`0x64e650`); `mask` is then unused.
        shade: bool,
    },
    /// `<layerclear>`: the story layer `id` under `parent` goes, or without an `id` every story layer under `parent`.
    /// The PC's handler (`0x6586e0`) works in the container `parent` names (`0x51a750`: `back`, `chara`, `cutin`,
    /// `front`, any other the story layers') and finds `id` there by name (`0x658a30`); characters are `chara`'s.
    /// Above 0, `ms` fades each layer out as a `<charclear>` fades a character: the same leave (`0x658900`).
    LayerClear {
        parent: Option<String>,
        id: Option<String>,
        ms: u32,
    },
    /// `<layer parent='back'>` with a movie source: movie `src` becomes the background and plays once.
    Movie { src: String },
    /// `<imgblk>` or `</imgblk>`: the changes between show together under one crossfade.
    ImageBlock(ImageBlock),
    /// `<scene caption>`: the scene `caption` names is passed, for the Extra scene list (`0x64cef0` -> `0x648730`).
    Scene { caption: String },
    /// `<layer>`: story layer `id` takes picture `src` if given, and tweens to the given values over `ms`.
    /// Positions are in the 800x600 picture page: page point `center` is drawn at `position`, scaled by `scale`
    /// about it and turned `rotate` degrees clockwise about it (`0x6565c0`). `accel` is the tag's: -1 slows the tweens
    /// towards their end, 1 starts them slow, 0 runs them linearly.
    Layer {
        parent: Option<String>,
        id: String,
        src: Option<LayerSource>,
        position: Option<[f32; 2]>,
        center: Option<[f32; 2]>,
        scale: Option<f32>,
        rotate: Option<f32>,
        opacity: Option<f32>,
        ms: u32,
        accel: i8,
        /// `mask-src`: the rule picture a picture change runs through (`0x658900`); none for an even crossfade.
        mask: Option<String>,
    },
    /// `<char>`: character `name` shows `expression` in `dress` (none: the dress it wears) at page x `place` (none:
    /// where it stands), cross-fading over `ms`. The script does not wait for it.
    Char {
        name: String,
        dress: Option<String>,
        expression: String,
        place: Option<f32>,
        ms: u32,
    },
    /// `<charclear>`: character `name` (none: every character) fades out over `ms`. The PC's handler (`0x65ed50`)
    /// reads `tm` in ms, else `time` in seconds, 0.5 s by default, and expands into one `<layerclear parent='chara'>`
    /// per character (`0x65e100`, `0x65d670`), which `OL3D` fades as a change with no new picture.
    CharClear { name: Option<String>, ms: u32 },
    /// Message 162: a character other than `name` standing at page x `x` leaves over 0.35 s, as the PC's
    /// `<layer time='0.35'>` through `0x65d670` expands into a `<layerclear parent='chara'>` (it waits for nothing).
    SlotLeave { name: String, x: f32 },
    /// `_ms_message`: message `index` joins the page.
    Message(u32),
    /// `_ms_clear`: the page empties.
    MessageClear,
    /// `_ms_out`: the page's next segment starts its reveal.
    MessageOut,
    /// Message 104: the next segments type at `ms` per glyph, or at the player's speed when `None`. The PC reads the
    /// speed as a segment starts (`0x650150`); a saved field (`0x65fe75`).
    TextSpeed { ms: Option<u32> },
    /// Message 105: the window's text lays out at the PC's `FontSize` `size`, or the configured one when `None`
    /// (`0x660050`, read by `0x65f890`); a saved field (`0x65fe17`).
    FontSize { size: Option<u32> },
    /// Message 173: the window places its text block by `flags`, the PC's `0x65ffa0` byte (high nibble vertical, low
    /// nibble horizontal), until the next message 173.
    MessageAlign { flags: u8 },
    /// Messages 190 and 191: the `<cg>` picture's filter (`character` false) or the characters' becomes `text`, the
    /// PC's filter string (`scene::filter::parse`); the empty string clears it. It applies at once to the pictures
    /// shown and to every later one of its kind.
    Filter { character: bool, text: String },
    /// The page's speaker is `name` until the page empties.
    Speaker { name: String },
    /// `MALIE_LABLE`: the script enters label `name`, whose read record the PC's `SkipMode` `auto` gate reads next.
    Label { name: String },
    /// Voice line `name` (`voice/`) plays now.
    Voice { name: String },
    /// `<se>` or message 143: sound effect `src` (`se/<src>.ogg`) plays at play volume `volume` (1 is the PC's 100),
    /// looping with no gap until the next effect or `<sestop>` when `looping`. The effect it replaces fades out over
    /// `cut_ms` (0: stops at once); this one rises from silence over `rise_ms`.
    Se {
        src: String,
        volume: f32,
        looping: bool,
        cut_ms: u32,
        rise_ms: u32,
    },
    /// `<sound>`: the music track starts playing `src` (`bgm/<src>.ogg`) if given, and its play volume moves to
    /// `volume` (1 is the PC's 100) over `fade`, in a straight line. `fade` (`fade-time`) is in seconds: the PC's
    /// `volume=0.3 fade-time=5` ran 5,000 ms (sound-volume run 1). Message 140 comes as `<sound>` with its ms in
    /// seconds.
    Sound {
        src: Option<String>,
        volume: Option<f32>,
        fade: f32,
    },
    /// Message 141: the music fades to silence over `fade` seconds, then stops.
    MusicStop { fade: f32 },
    /// `<sestop>`: the sound effect fades to silence over `ms`, then stops (`0x64d000` hands `0x626d80` the ms).
    SeStop { ms: u32 },
    /// `<msgframe>`: the message window takes frame `src` if given and shows or hides by `visible` if given
    /// (`0x64cb00`).
    MessageFrame {
        src: Option<String>,
        visible: Option<bool>,
    },
    /// `<message color=…>`: the window's text colour by name, until the next one.
    MessageColor { color: String },
    /// `<shake>`: the screen shakes by `amplitude` pixels for `ms`, on y for `shake?` and on x for `hshake?`
    /// (`0x64d070` hands the `src` query to `0x61ffa0`; the effect parser `0x55cfd0` builds `0x5605c0`). A `looping`
    /// one (`shakeloop?`, `hshakeloop?`) runs the same period again until a [`Command::ShakeStop`] or the next shake.
    Shake {
        amplitude: f32,
        ms: u32,
        vertical: bool,
        looping: bool,
    },
    /// `<shake src='stop'>`, or a `<shake>` that builds nothing: the running shake ends at once (`0x55d021` releases
    /// the effect).
    ShakeStop,
    /// `<layercamera>`: the camera over the stage tweens to `position` (the page point at the display's centre) and
    /// `zoom` over `ms` along `curve`, each from its last target (research/layers-and-characters.md, `0x656af0`).
    /// `rotate` turns the camera that many degrees; the picture turns counter-clockwise about the display's centre.
    Camera {
        position: Option<[f32; 2]>,
        zoom: Option<f32>,
        rotate: Option<f32>,
        ms: u32,
        curve: Curve,
    },
    /// `<ef src=…>`: the screen is captured and effect SVG `src` (`$` in it names the capture) plays over it once.
    /// **Assumed**: the script does not wait for it (the PC's wait is not read).
    Effect { src: String },
}

impl Command {
    /// Gives a character's or a layer's change no time of its own, as every one inside an `<imgblk>` has: the PC's reader
    /// of their `time` (`0x65bac0`, 8 callers) returns 0 while the block's flag is up, and the block's crossfade shows
    /// them (pictures-3 `diff-b3.txt`: no character's own fade in the PC's block).
    pub const fn end_at_once(&mut self) {
        if let Self::Char { ms, .. }
        | Self::CharClear { ms, .. }
        | Self::Layer { ms, .. }
        | Self::LayerClear { ms, .. } = self
        {
            *ms = 0;
        }
    }
}

/// The picture a `<layer>` takes. The PC's handler (`0x659db0`) reads `src` first and `char-src` only without one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayerSource {
    Picture(String),
    /// `char-src`: the picture a `<char>` shows for character `name` in `expression` and `dress` (none: no dress yet),
    /// in the characters' filter (`0x6594f0`).
    Chara {
        name: String,
        expression: String,
        dress: Option<String>,
    },
}

/// A camera tween's curve by its `accel` (`0x6577b0`).
///
/// -1 is the PC's curve 0x20, the `<layer>` pan measured as easeOutSine; 1 is 0x1f, a camera pan measured as
/// easeInSine (main-22 `a2`: 20 reads, 0 off); 2 (0x21) is **assumed** easeInOutSine, its neighbour in that table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Linear,
    OutSine,
    InSine,
    InOutSine,
}

/// Something the natives saw and the scene does not take yet.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unknown {
    Tag(String),
    Message(u32),
    Native(String),
}

/// One option of message 116: its word (the id with [`OPTION_ENABLED`] when it can be picked) and the text its
/// second argument names, empty when that is not a data string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceOption {
    pub word: u32,
    pub text: String,
}

/// The natives' part of a save: the choice being built or waited on, and the music track.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub options: Option<Vec<ChoiceOption>>,
    pub shown: Option<Vec<ChoiceOption>>,
    pub unanswered: Option<Vec<u32>>,
    pub track: u32,
    pub effect_loop: bool,
    /// Each character's record: see [`Natives::records`].
    pub records: Vec<Record>,
}

/// What the PC's record of a character (array `0x8911b4`, made by `0x65bb70`) keeps between its `<char>`s.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    /// The character's own slot, by page x: the last a `<char pl>` or message 162 put it in (`0x65c9a0` sets the
    /// record's `+0x14`). A `<char>` without `pl` goes back to it (`0x65c6c0`); none: the record's centre (-1).
    pub slot: Option<i16>,
    /// The last dress a `<char dr>` or `<layer char-src>` named (`0x65c880` sets `+0xc` only from a dress that is not
    /// empty). A `<char>` without `dr` wears it (`0x6517cc`, `0x6596de`).
    pub dress: Option<String>,
}

/// Message 162's slide: the character (`None` until message 158 names one), its slot, accel and time in ms.
#[derive(Clone, Default)]
struct Slide {
    character: Option<String>,
    slot: u32,
    accel: u32,
    ms: u32,
}

/// Where each character on screen stands, by page x, as the commands issued so far leave the screen: a `<char pl>`
/// asks it whether another character stands in its slot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing(Vec<(String, f32)>);

impl Standing {
    /// The characters `standing` names, each at its page x.
    #[must_use]
    pub const fn new(standing: Vec<(String, f32)>) -> Self {
        Self(standing)
    }

    /// Takes `command` as the frame step applies it.
    pub fn take(&mut self, command: &Command) {
        match command {
            Command::Cg { .. } | Command::CharClear { name: None, .. } => self.0.clear(),
            Command::CharClear {
                name: Some(name), ..
            } => self.0.retain(|(standing, _)| standing != name),
            Command::SlotLeave { name, x } => self
                .0
                .retain(|(standing, at)| standing == name || (at - x).abs() >= 0.5),
            Command::Layer {
                parent: Some(parent),
                id,
                src: None,
                position: Some([x, _]),
                ..
            } if parent == "chara" => {
                if let Some(standing) = self.0.iter_mut().find(|(name, _)| name == id) {
                    standing.1 = *x;
                }
            }
            Command::Char { name, place, .. } => {
                let at = self.0.iter().position(|(standing, _)| standing == name);
                let x = place
                    .or_else(|| at.map(|at| self.0[at].1))
                    .unwrap_or(CHARA_CENTRE);
                match at {
                    Some(at) => self.0[at].1 = x,
                    None => self.0.push((name.clone(), x)),
                }
            }
            _ => {}
        }
    }

    /// The page x character `name` stands at, if it stands.
    #[must_use]
    pub fn x_of(&self, name: &str) -> Option<f32> {
        self.0
            .iter()
            .find(|(standing, _)| standing == name)
            .map(|&(_, x)| x)
    }

    /// The character other than `name` standing at page x `x`, if one does.
    #[must_use]
    pub fn other_at(&self, name: &str, x: f32) -> Option<&str> {
        self.0
            .iter()
            .find(|(standing, at)| standing != name && (at - x).abs() < 0.5)
            .map(|(standing, _)| standing.as_str())
    }
}

#[derive(Clone)]
pub struct Natives<'a> {
    exec: &'a Exec,
    arguments: Vec<Arg>,
    /// The scene commands since the frame step last drained them.
    pub commands: Vec<Command>,
    pub unknown: BTreeMap<Unknown, u32>,
    options: Option<Vec<ChoiceOption>>,
    shown: Option<Vec<ChoiceOption>>,
    picks: std::vec::IntoIter<u32>,
    /// The enabled options of the choice the last [`Wait::Unanswered`] stopped at.
    pub unanswered: Option<Vec<u32>>,
    /// The track message 140 started, 0 once message 141 stopped it.
    track: u32,
    /// The `<se>` channel's loop word: message 182 or the last `<se>`'s `loop='true'` sets it.
    effect_loop: bool,
    /// The tag messages 230 and 231 are building, without its closing `>`.
    built: Option<String>,
    /// What messages 158 to 161 set for message 162's slide.
    slide: Slide,
    /// The characters on screen before [`Natives::commands`] apply; the frame step sets it before each run.
    pub standing: Standing,
    /// What the next `System_GetResult` outside a choice returns.
    pub result: u32,
    /// Each character's record. A `<charclear>` or a `<cg>` keeps it; only the game reset (`0x61ea00` ->
    /// `0x65c230`) forgets it, and a save keeps the records (`0x65d570`).
    records: Vec<Record>,
    /// Set by `MalieSystem_Menu_disable`, cleared by `MalieSystem_Menu_enable`: the menu stays closed while it is set
    /// (`malie_fabula.exe` `0x88f978`, research/screens.md, "When a screen may not open").
    pub menu_disabled: bool,
}

impl<'a> Natives<'a> {
    /// `picks` answers the script's choices in order.
    #[must_use]
    pub fn new(exec: &'a Exec, picks: Vec<u32>) -> Self {
        Self {
            exec,
            arguments: Vec::new(),
            commands: Vec::new(),
            unknown: BTreeMap::new(),
            options: None,
            shown: None,
            picks: picks.into_iter(),
            unanswered: None,
            track: 0,
            effect_loop: false,
            built: None,
            slide: Slide::default(),
            standing: Standing::default(),
            result: 0,
            records: Vec::new(),
            menu_disabled: false,
        }
    }

    #[must_use]
    pub fn state(&self) -> State {
        State {
            options: self.options.clone(),
            shown: self.shown.clone(),
            unanswered: self.unanswered.clone(),
            track: self.track,
            effect_loop: self.effect_loop,
            records: self.records.clone(),
        }
    }

    pub fn restore(&mut self, state: State) {
        self.options = state.options;
        self.shown = state.shown;
        self.unanswered = state.unanswered;
        self.track = state.track;
        self.effect_loop = state.effect_loop;
        self.records = state.records;
    }

    /// The natives of a fresh start, keeping the run's own: the picks not used yet and the unknown counts.
    #[must_use]
    pub fn fresh(&self) -> Self {
        Self {
            picks: self.picks.clone(),
            unknown: self.unknown.clone(),
            ..Self::new(self.exec, Vec::new())
        }
    }

    /// A copy that issues no earlier commands and answers choices from `picks`, for running the script ahead.
    #[must_use]
    pub fn speculative(&self, picks: Vec<u32>) -> Self {
        Self {
            commands: Vec::new(),
            picks: picks.into_iter(),
            unanswered: None,
            ..self.clone()
        }
    }

    /// Answers the choice the last [`Wait::Unanswered`] stopped at with option `picked`, as the player's pick does.
    /// Returns the value `System_GetResult` hands the script.
    ///
    /// # Errors
    /// When no choice is open or `picked` is not one of its enabled options.
    pub fn answer(&mut self, picked: u32, sink: &mut impl Sink) -> Result<u32, String> {
        if self
            .unanswered
            .take_if(|enabled| enabled.contains(&picked))
            .is_none()
        {
            return Err(format!(
                "option {picked} is not an enabled option of an open choice"
            ));
        }
        let shown = self.shown.take().unwrap_or_default();
        let count = u32::try_from(shown.len()).unwrap_or(u32::MAX);
        sink.event(&Event::Choice { count, picked });
        Ok(picked)
    }

    /// The text of each enabled option of the choice the last [`Wait::Unanswered`] stopped at, in
    /// [`Natives::unanswered`]'s order.
    #[must_use]
    pub fn unanswered_texts(&self) -> Vec<&str> {
        if self.unanswered.is_none() {
            return Vec::new();
        }
        self.shown
            .iter()
            .flatten()
            .filter(|option| option.word & OPTION_ENABLED != 0)
            .map(|option| option.text.as_str())
            .collect()
    }

    fn data(&self, value: u32) -> Option<String> {
        let offset = value.checked_sub(DATA_BASE)?;
        let units = self.exec.data_utf16(offset)?;
        Some(String::from_utf16_lossy(&units))
    }

    fn count(&mut self, unknown: Unknown, sink: &mut impl Sink) {
        let (kind, name) = match &unknown {
            Unknown::Tag(name) => ("tag", name.clone()),
            Unknown::Message(code) => ("message", code.to_string()),
            Unknown::Native(name) => ("native", name.clone()),
        };
        sink.event(&Event::Unknown { kind, name: &name });
        *self.unknown.entry(unknown).or_default() += 1;
    }

    fn tag(&mut self, text: &str, sink: &mut impl Sink) -> Option<Wait> {
        let (name, attrs) = tag::parse(text);
        sink.event(&Event::Tag {
            name,
            attrs: &attrs,
        });
        let attr = |key| tag::attr(&attrs, key);
        match name {
            "cg" => return self.cg(&attrs, sink),
            "layerclear" if attr("parent") == Some("chara") => {
                self.commands.push(Command::CharClear {
                    name: attr("id").map(str::to_owned),
                    ms: attr("time").map_or(0, tag::seconds),
                });
            }
            "layerclear" => self.commands.push(Command::LayerClear {
                parent: attr("parent").map(str::to_owned),
                id: attr("id").map(str::to_owned),
                // The clear handler reads `time` through `0x65bac0`, the seconds reader `0x655dd0`.
                ms: attr("time").map_or(0, tag::seconds),
            }),
            "layerwait" if attr("type") == Some("movie") => return Some(Wait::Movie),
            "layerwait" => return Some(layer_wait(&attrs)),
            "movie" => return self.movie(attr("src").unwrap_or_default(), sink),
            "charclear" => self.commands.push(Command::CharClear {
                name: attr("na")
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
                ms: attr("tm").map_or_else(
                    || attr("time").map_or(CHARCLEAR_DEFAULT_MS, tag::seconds),
                    tag::millis,
                ),
            }),
            "char" => return self.char(&attrs, sink),
            "layer" => self.layer(&attrs, sink),
            // The PC's handler (`0x64cfe0`) stops every playing effect at once before it reads the tag, then plays
            // `src` at `volume` × 100 (`0x6264c0`, default 1), setting the channel's loop word from `loop='true'`
            // (`0x626da0`). Without a src it only fades a channel it just stopped.
            "se" => match attr("src").filter(|src| !src.is_empty()) {
                Some(src) => {
                    self.effect_loop = attr("loop") == Some("true");
                    self.commands.push(Command::Se {
                        src: src.to_owned(),
                        volume: attr("volume")
                            .and_then(|value| value.trim().parse().ok())
                            .unwrap_or(1.0),
                        looping: self.effect_loop,
                        cut_ms: 0,
                        rise_ms: 0,
                    });
                }
                None => self.commands.push(Command::SeStop { ms: 0 }),
            },
            "sound" => self.sound(&attrs, sink),
            "wait" => return Some(Wait::Time(attr("time").map_or(0, tag::seconds))),
            "sestop" => self.commands.push(Command::SeStop {
                ms: attr("time").map_or(0, tag::seconds),
            }),
            "msgframe" => self.commands.push(Command::MessageFrame {
                src: attr("src").map(str::to_owned),
                visible: attr("visibility").map(|value| !matches!(value, "false" | "hidden")),
            }),
            "message" => match attr("color") {
                Some(color) => self.commands.push(Command::MessageColor {
                    color: color.to_owned(),
                }),
                None => self.count(Unknown::Tag("message without color".to_owned()), sink),
            },
            "shake" => return self.shake(attr("src").unwrap_or_default(), sink),
            "ef" => match attr("src").filter(|src| !src.is_empty()) {
                Some(src) => {
                    self.commands.push(Command::Effect {
                        src: src.to_owned(),
                    });
                    return Some(Wait::Effect);
                }
                None => self.count(Unknown::Tag("ef without src".to_owned()), sink),
            },
            "layercamera" => self.layer_camera(&attrs, sink),
            // All 182 blocks carry no attribute: `0x64e650` builds `<effect class='overlap' mask='' time=''>`, whose
            // blank time keeps the overlap's 1.0 s default (`0x5469d0` -> `0x64e610`, blank test `0x698e70`).
            "imgblk" => self.commands.push(Command::ImageBlock(ImageBlock::Open)),
            "/imgblk" => {
                self.commands
                    .push(Command::ImageBlock(ImageBlock::End { ms: CG_DEFAULT_MS }));
                return Some(Wait::Transition);
            }
            // The PC stores `enable` as bit 0x2 of [0x7bd640] (`0x64c0ac`), but its one getter (`0x65f960`) masks that
            // bit off for all 8 readers: only the save keeps it, and nothing on screen changes (script-fixes-4).
            "novel" => {}
            "scene" => self.commands.push(Command::Scene {
                caption: attr("caption").unwrap_or_default().to_owned(),
            }),
            _ => self.count(Unknown::Tag(name.to_owned()), sink),
        }
        None
    }

    /// `<cg>`: a whole-screen change, which the script waits for.
    fn cg(&mut self, attrs: &[(&str, &str)], sink: &mut impl Sink) -> Option<Wait> {
        let attr = |key| tag::attr(attrs, key);
        let Some(src) = attr("src") else {
            self.count(Unknown::Tag("cg without src".to_owned()), sink);
            return None;
        };
        // The `<cg>` time reader (`0x64e610`) goes through the seconds reader `<wait>` uses (`0x655dd0`).
        let ms = attr("time")
            .filter(|time| !time.trim().is_empty())
            .map_or(CG_DEFAULT_MS, tag::seconds);
        self.commands.push(Command::Cg {
            src: src.to_owned(),
            mask: attr("mask")
                .filter(|mask| !mask.is_empty())
                .map(str::to_owned),
            ms,
            // `0x64e5d0`: a blank value keeps the default, any other but `true` (any case) is false, so the
            // script's `false` (69 strings) and `flase` (1) keep the window.
            hide: attr("msg-hide")
                .is_none_or(|hide| hide.trim().is_empty() || hide.eq_ignore_ascii_case("true")),
            shade: attr("wipe") == Some("shade"),
        });
        // At `0x64c4c4` a time at or under 0.0 (`0x7a3170`) skips the transition and its wait: the script runs on.
        (ms > 0).then_some(Wait::Transition)
    }

    /// `<char>`. Without `pl` the character goes back to its own slot (`0x65c6c0`), or stands where it stands (the
    /// centre when it never stood); without `dr` it wears its record's dress. Into a slot another character stands in, the PC's handler (`0x65eb30`-`0x65ebc9`) first runs
    /// `<charclear src='other' time='T'>` and `<wait time='T'>`, T `tm` in ms or else `time` in seconds (0.5 s by
    /// default), so the other fades out as this one fades in, and the script waits T.
    fn char(&mut self, attrs: &[(&str, &str)], sink: &mut impl Sink) -> Option<Wait> {
        let attr = |key| tag::attr(attrs, key).filter(|value| !value.is_empty());
        if attr("na").is_none()
            && let Some(src) = attr("src")
        {
            return self.char_src(src, attr("position"), sink);
        }
        let (Some(name), Some(expression)) = (attr("na"), attr("ex")) else {
            self.count(Unknown::Tag("char without na or ex".to_owned()), sink);
            return None;
        };
        let place = match attr("pl") {
            Some(place) => {
                let x = tag::char_place(place);
                if x.is_none() {
                    self.count(Unknown::Tag(format!("char pl={place}")), sink);
                }
                x.inspect(|&x| self.keep_slot(name, x))
            }
            None => self.slot_of(name),
        };
        let ms = attr("tm").map_or(0, tag::millis);
        let wait = place.and_then(|x| self.clear_slot(name, x, attr("tm"), attr("time")));
        let dress = self.dress(name, attr("dr"));
        self.commands.push(Command::Char {
            name: name.to_owned(),
            dress,
            expression: expression.to_owned(),
            place,
            ms,
        });
        wait
    }

    /// `<char src position>`: `src` is up to three words, name, expression and dress (`0x65e590` -> `0x649660`), and
    /// `position` the page point `x y z` the character stands at (`0x65e150`), at once. With a position the PC skips
    /// the slot (`0x65eab7`): no other character leaves and the script does not wait, and the character's own slot
    /// stays. marie places it at page x on the slots' line, so a y off that line or a depth off the centre's counts.
    fn char_src(
        &mut self,
        src: &str,
        position: Option<&str>,
        sink: &mut impl Sink,
    ) -> Option<Wait> {
        let mut words = src.split_whitespace();
        let (Some(name), Some(expression)) = (words.next(), words.next()) else {
            self.count(
                Unknown::Tag("char src without an expression".to_owned()),
                sink,
            );
            return None;
        };
        let point: Option<Vec<f32>> = position.map(|position| {
            position
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter_map(|part| part.parse().ok())
                .collect()
        });
        let place = match point.as_deref() {
            None => self.slot_of(name),
            Some(&[x, y, z]) if (y - f32::from(SLOT_Y)).abs() < 0.5 && z.abs() < 0.5 => Some(x),
            Some(_) => {
                self.count(
                    Unknown::Tag("char position off the slots' line".to_owned()),
                    sink,
                );
                return None;
            }
        };
        let dress = self.dress(name, words.next());
        self.commands.push(Command::Char {
            name: name.to_owned(),
            dress,
            expression: expression.to_owned(),
            place,
            ms: 0,
        });
        None
    }

    /// Character `name`'s record, made when it has none (`0x65c2b0`).
    fn record(&mut self, name: &str) -> &mut Record {
        let at = self
            .records
            .iter()
            .position(|record| record.name == name)
            .unwrap_or_else(|| {
                self.records.push(Record {
                    name: name.to_owned(),
                    ..Record::default()
                });
                self.records.len() - 1
            });
        &mut self.records[at]
    }

    /// Keeps page x `x` as character `name`'s own slot.
    fn keep_slot(&mut self, name: &str, x: f32) {
        let Some(&slot) = SLOT_X
            .iter()
            .find(|&&slot| (f32::from(slot) - x).abs() < 0.5)
        else {
            return;
        };
        self.record(name).slot = Some(slot);
    }

    /// The page x of character `name`'s own slot, if it has one.
    fn slot_of(&mut self, name: &str) -> Option<f32> {
        self.record(name).slot.map(f32::from)
    }

    /// The dress character `name` wears: `dr`, kept as its record's, or else the record's.
    fn dress(&mut self, name: &str, dr: Option<&str>) -> Option<String> {
        let record = self.record(name);
        if let Some(dress) = dr {
            record.dress = Some(dress.to_owned());
        }
        record.dress.clone()
    }

    /// The other character standing at page x `x`, once the commands issued so far apply, leaves over `tm` or `time`.
    fn clear_slot(
        &mut self,
        name: &str,
        x: f32,
        tm: Option<&str>,
        time: Option<&str>,
    ) -> Option<Wait> {
        let mut standing = self.standing.clone();
        for command in &self.commands {
            standing.take(command);
        }
        let other = standing.other_at(name, x)?.to_owned();
        let ms = tm.map_or_else(
            || time.map_or(CHARCLEAR_DEFAULT_MS, tag::seconds),
            tag::millis,
        );
        self.commands.push(Command::CharClear {
            name: Some(other),
            ms,
        });
        Some(Wait::Time(ms))
    }

    /// `<layercamera>`'s position, zoom and time in seconds (`0x655dd0`). The PC's handler (`0x657860`) never reads
    /// `opacity` or `src`, which 12 strings carry, so they are dropped as it drops them.
    fn layer_camera(&mut self, attrs: &[(&str, &str)], sink: &mut impl Sink) {
        const TAKEN: [&str; 7] = [
            "position", "zoom", "time", "accel", "rotate", "opacity", "src",
        ];
        for &(key, _) in attrs {
            if !TAKEN.contains(&key) {
                self.count(Unknown::Tag(format!("layercamera {key}")), sink);
            }
        }
        let number = |key| tag::attr(attrs, key).and_then(|value| value.trim().parse::<f32>().ok());
        let curve = match tag::attr(attrs, "accel").map(str::trim) {
            None => Curve::Linear,
            Some("-1") => Curve::OutSine,
            Some("1") => Curve::InSine,
            Some("2") => Curve::InOutSine,
            Some(other) => {
                self.count(Unknown::Tag(format!("layercamera accel={other}")), sink);
                Curve::Linear
            }
        };
        self.commands.push(Command::Camera {
            position: tag::attr(attrs, "position").and_then(tag::point),
            zoom: number("zoom"),
            rotate: tag::attr(attrs, "rotate").and_then(tag::first_number),
            ms: tag::attr(attrs, "time").map_or(0, tag::seconds),
            curve,
        });
    }

    /// The shake effect as `0x55cfd0` parses it: each tag first ends the running shake (`0x55d021`), `stop` with it;
    /// no effect when `amp` is 0 or `time` is not positive, otherwise the shake, and for `shake` only a `<wait time>` of
    /// its length (`0x55d249`), so the script blocks while it runs: `hshake` (`0x55d2fb`) does not wait, nor do the
    /// looping kinds (`shakeloop`, `hshakeloop`: `0x5605c0`'s fourth argument).
    fn shake(&mut self, src: &str, sink: &mut impl Sink) -> Option<Wait> {
        let kind = src.split_once('?').map_or(src, |(kind, _)| kind);
        let (vertical, looping) = match kind {
            "shake" => (true, false),
            "hshake" => (false, false),
            "shakeloop" => (true, true),
            "hshakeloop" => (false, true),
            "stop" => {
                self.commands.push(Command::ShakeStop);
                return None;
            }
            _ => {
                self.count(Unknown::Tag(format!("shake {kind}")), sink);
                self.commands.push(Command::ShakeStop);
                return None;
            }
        };
        let query = tag::query(src);
        let Some(amplitude) = tag::attr(&query, "amp").and_then(|value| value.parse::<f32>().ok())
        else {
            self.count(Unknown::Tag("shake without amp".to_owned()), sink);
            self.commands.push(Command::ShakeStop);
            return None;
        };
        let ms = tag::attr(&query, "time").map_or(0, tag::seconds);
        if amplitude == 0.0 || ms == 0 {
            self.commands.push(Command::ShakeStop);
            return None;
        }
        self.commands.push(Command::Shake {
            amplitude,
            ms,
            vertical,
            looping,
        });
        (vertical && !looping).then_some(Wait::Time(ms))
    }

    fn sound(&mut self, attrs: &[(&str, &str)], sink: &mut impl Sink) {
        const TAKEN: [&str; 3] = ["src", "volume", "fade-time"];
        for &(key, value) in attrs {
            // `loop='true'` is the play call's default (`0x6264e4`, row 44): every track loops. The exe holds no
            // `fadetime` string, so the PC reads past the misspelling.
            let read_past = (key == "loop" && value == "true") || key == "fadetime";
            if !TAKEN.contains(&key) && !read_past {
                self.count(Unknown::Tag(format!("sound {key}")), sink);
            }
        }
        let number = |key| tag::attr(attrs, key).and_then(|value| value.trim().parse().ok());
        // The PC reads the name as a number (`0x626653`), so `3` plays track 03; one that ends in a letter is a file's.
        let src = tag::attr(attrs, "src")
            .filter(|src| !src.is_empty())
            .map(|src| src.parse().map_or_else(|_| src.to_owned(), track_name));
        // A new track starts at play volume 100 unless the tag gives one, so a fade-out's 0 does not carry over. The
        // PC's play call (`0x64a970`) got 100 on all 49 starts of sound-volume run 1, the 9 `<se>` without a volume
        // among them; a bare `<sound src>` there is assumed alike (one site in exec.dat, sound-volume-3).
        let default = src.as_ref().map(|_| 1.0);
        self.commands.push(Command::Sound {
            src,
            volume: number("volume").or(default),
            // The PC reads `fade-time` through the seconds reader `<wait>` uses (`0x655dd0` at `0x626503`), so `2s` is 2.
            fade: tag::attr(attrs, "fade-time").map_or(0.0, |fade| seconds(tag::seconds(fade))),
        });
    }

    /// The PC plays track `track` at full volume.
    fn music(&mut self, track: u32, fade_ms: u32) {
        if track == self.track {
            return;
        }
        self.track = track;
        self.commands.push(Command::Sound {
            src: Some(track_name(track)),
            volume: Some(1.0),
            fade: seconds(fade_ms),
        });
    }

    /// The PC's `<movie>` expansion, tag for tag: the window hides, the movie becomes the background, the characters
    /// and story layers go, and the script waits for the movie. The skip is allowed on a first viewing too: the PC
    /// marks the movie seen before the wait (movies-fix-2, `CGModeInfo_EntryCheck` at seq 3159).
    fn movie(&mut self, src: &str, sink: &mut impl Sink) -> Option<Wait> {
        if src.is_empty() {
            self.count(Unknown::Tag("movie without src".to_owned()), sink);
            return None;
        }
        let tags = [
            "<msgframe visibility='hidden'>".to_owned(),
            format!(
                "<layer id=\"bg\" parent=\"back\" src=\"<param src-type='movie' src='{src}' width='1024' height='600' loop=''>\">"
            ),
            "<layerclear parent='chara'>".to_owned(),
            "<layerclear>".to_owned(),
        ];
        for tag in tags {
            self.tag(&tag, sink);
        }
        self.tag(
            "<layerwait id='bg' parent='back' type='movie' cancel=''>",
            sink,
        )
    }

    /// The end of a [`Wait::Movie`]: the window shows again, the last tag of the PC's `<movie>` expansion.
    pub fn end_movie(&mut self, sink: &mut impl Sink) {
        self.tag("<msgframe visibility='visible'>", sink);
    }

    /// `<layer id=bg parent=back src=<param src-type=movie src=…>>`: the movie background `<movie>` sets. `loop=''`
    /// plays it once. The layer's 1024x600 size is not taken: how the PC places an 800x600 movie in it is unmeasured.
    fn movie_layer(&mut self, attrs: &[(&str, &str)], sink: &mut impl Sink) {
        let source = tag::attr(attrs, "src").unwrap_or_default();
        let (_, param) = tag::parse(source);
        match (tag::attr(&param, "src-type"), tag::attr(&param, "src")) {
            (Some("movie"), Some(src)) if !src.is_empty() => self.commands.push(Command::Movie {
                src: src.to_owned(),
            }),
            _ => self.count(Unknown::Tag("layer parent=back".to_owned()), sink),
        }
    }

    fn layer(&mut self, attrs: &[(&str, &str)], sink: &mut impl Sink) {
        const TAKEN: [&str; 11] = [
            "parent", "id", "src", "char-src", "position", "center", "scale", "rotate", "opacity",
            "time", "accel",
        ];
        if tag::attr(attrs, "parent") == Some("back") {
            self.movie_layer(attrs, sink);
            return;
        }
        let Some(id) = tag::attr(attrs, "id") else {
            self.count(Unknown::Tag("layer without id".to_owned()), sink);
            return;
        };
        for &(key, _) in attrs {
            if !TAKEN.contains(&key) {
                self.count(Unknown::Tag(format!("layer {key}")), sink);
            }
        }
        let number = |key| tag::attr(attrs, key).and_then(|value| value.trim().parse().ok());
        let src = self.layer_source(attrs, sink);
        // The PC's curve table (`0x6577b0`) sends `accel='0'` where it sends no accel: its default.
        let accel = match tag::attr(attrs, "accel").map(str::trim) {
            None | Some("0") => 0,
            Some("-1") => -1,
            Some("1") => 1,
            Some(other) => {
                self.count(Unknown::Tag(format!("layer accel={other}")), sink);
                0
            }
        };
        self.commands.push(Command::Layer {
            parent: tag::attr(attrs, "parent").map(str::to_owned),
            id: id.to_owned(),
            src,
            position: tag::attr(attrs, "position").and_then(tag::point),
            center: tag::attr(attrs, "center").and_then(tag::point),
            scale: number("scale"),
            // The vector reader `center` takes (`0x655960`); the layer keeps its first number (`0x6566b0`).
            rotate: tag::attr(attrs, "rotate").and_then(tag::first_number),
            opacity: number("opacity"),
            // The layer handler reads `time` through the seconds reader `<wait>` uses (`0x655dd0` at `0x659a43`).
            ms: tag::attr(attrs, "time").map_or(0, tag::seconds),
            accel,
            mask: tag::attr(attrs, "mask-src")
                .filter(|mask| !mask.is_empty())
                .map(str::to_owned),
        });
    }

    /// A `<layer>`'s `src`, else its `char-src`: up to three words, name, expression and dress (`0x649660`), the
    /// dress kept as the character's record's when not empty (`0x65c880`) and the record's taken without one
    /// (`0x65c7e0`). The PC takes the record's expression without one too (`0x65c800`); marie keeps none, and every
    /// script string names one.
    fn layer_source(
        &mut self,
        attrs: &[(&str, &str)],
        sink: &mut impl Sink,
    ) -> Option<LayerSource> {
        let attr = |key| tag::attr(attrs, key).filter(|value| !value.is_empty());
        if let Some(src) = attr("src") {
            return Some(LayerSource::Picture(src.to_owned()));
        }
        let mut words = attr("char-src")?.split_whitespace();
        let (Some(name), Some(expression)) = (words.next(), words.next()) else {
            self.count(
                Unknown::Tag("layer char-src without an expression".to_owned()),
                sink,
            );
            return None;
        };
        let dress = self.dress(name, words.next());
        Some(LayerSource::Chara {
            name: name.to_owned(),
            expression: expression.to_owned(),
            dress,
        })
    }

    /// Messages 230, 231 and 232: a tag named, given an attribute, and run.
    fn build_tag(&mut self, code: u32, rest: &[u32], sink: &mut impl Sink) -> Option<Wait> {
        match code {
            MESSAGE_TAG_NAME => {
                self.built = rest
                    .first()
                    .and_then(|&name| self.data(name))
                    .map(|name| format!("<{name}"));
            }
            MESSAGE_TAG_ATTRIBUTE => {
                let key = rest.first().and_then(|&key| self.data(key));
                let value = rest.get(1).and_then(|&value| self.data(value));
                match (&mut self.built, key, value) {
                    (Some(built), Some(key), Some(value)) => {
                        built.extend([" ", key.as_str(), "='", value.as_str(), "'"]);
                    }
                    _ => self.count(Unknown::Message(MESSAGE_TAG_ATTRIBUTE), sink),
                }
            }
            _ => match self.built.take() {
                Some(built) => return self.tag(&format!("{built}>"), sink),
                None => self.count(Unknown::Message(MESSAGE_TAG_RUN), sink),
            },
        }
        None
    }

    /// Messages 158 to 162. 162 (`0x65dd90`) does nothing until 158 names a character. Then a character other than it
    /// standing in the slot leaves over 0.35 s ([`Command::SlotLeave`]), and the character slides to the slot as a
    /// `<layer parent='chara'>` tag the script waits for with `<layerwait parent='chara'>`. Accel 2 eases out, 3 in.
    fn slide(&mut self, code: u32, rest: &[u32], sink: &mut impl Sink) -> Option<Wait> {
        let first = rest.first().copied().unwrap_or(0);
        match code {
            MESSAGE_SLIDE_CHARACTER => self.slide.character = self.data(first),
            MESSAGE_SLIDE_SLOT => self.slide.slot = first,
            MESSAGE_SLIDE_ACCEL => self.slide.accel = first,
            MESSAGE_SLIDE_TIME => self.slide.ms = first,
            _ => {
                let name = self.slide.character.clone()?;
                let Some(slot) = usize::try_from(self.slide.slot % 5)
                    .ok()
                    .filter(|_| self.slide.slot < SLOTS)
                else {
                    self.count(Unknown::Message(MESSAGE_SLIDE_RUN), sink);
                    return None;
                };
                let (x, z) = (SLOT_X[slot], SLOT_Z[slot]);
                let accel = match self.slide.accel {
                    2 => -1,
                    3 => 1,
                    _ => 0,
                };
                let seconds = f64::from(self.slide.ms) / 1000.0;
                self.keep_slot(&name, f32::from(x));
                self.commands.push(Command::SlotLeave {
                    name: name.clone(),
                    x: f32::from(x),
                });
                let layer = format!(
                    "<layer parent='chara' id='{name}' position='{x} {SLOT_Y} {z}' scale='1.000000' accel='{accel}' time='{seconds:.6}'>"
                );
                self.tag(&layer, sink);
                return self.tag("<layerwait parent='chara'>", sink);
            }
        }
        None
    }

    /// `FrameLayer_SendMessage` to the `malie` frame layer (handler `0x64af30`): its message `code` with the arguments after it.
    fn message(&mut self, code: u32, rest: &[u32], sink: &mut impl Sink) -> Option<Wait> {
        match code {
            MESSAGE_PAGE | MESSAGE_PAUSE => return Some(Wait::Key),
            MESSAGE_WAIT => return Some(Wait::Time(rest.first().copied().unwrap_or(0))),
            MESSAGE_CHOICE_OPEN => self.options = Some(Vec::new()),
            MESSAGE_CHOICE_OPTION => {
                if let Some(&word) = rest.first() {
                    let text = rest
                        .get(1)
                        .and_then(|&text| self.data(text))
                        .unwrap_or_default();
                    if let Some(options) = &mut self.options {
                        options.push(ChoiceOption { word, text });
                    }
                }
            }
            MESSAGE_CHOICE_SHOW => self.shown = self.options.take(),
            MESSAGE_TITLE_POINT => return Some(Wait::TitlePoint),
            MESSAGE_SCENARIO_END => return Some(Wait::ScenarioEnd),
            MESSAGE_APPEND => match rest {
                [_, index, ..] => self.commands.push(Command::Message(*index)),
                _ => self.count(Unknown::Message(MESSAGE_APPEND), sink),
            },
            MESSAGE_CLEAR => self.commands.push(Command::MessageClear),
            MESSAGE_CG_FILTER | MESSAGE_CHAR_FILTER => {
                match rest.get(1).and_then(|&text| self.data(text)) {
                    Some(text) => {
                        let character = code == MESSAGE_CHAR_FILTER;
                        self.commands.push(Command::Filter { character, text });
                    }
                    _ => self.count(Unknown::Message(code), sink),
                }
            }
            MESSAGE_OUT => self.commands.push(Command::MessageOut),
            MESSAGE_ALIGN => match rest.first().and_then(|&position| align_flags(position)) {
                Some(flags) => self.commands.push(Command::MessageAlign { flags }),
                None => self.count(Unknown::Message(MESSAGE_ALIGN), sink),
            },
            MESSAGE_MUSIC => match rest.first() {
                Some(&track) if track > 0 => {
                    self.music(track, rest.get(1).copied().unwrap_or(0));
                }
                _ => self.count(Unknown::Message(MESSAGE_MUSIC), sink),
            },
            MESSAGE_EFFECT_LOOP => {
                self.effect_loop = rest.first().is_some_and(|&looping| looping != 0);
                if !self.effect_loop {
                    self.commands.push(Command::SeStop { ms: 0 });
                }
            }
            MESSAGE_EFFECT => match rest.first() {
                Some(&effect) if effect > 0 => self.commands.push(Command::Se {
                    src: format!("{effect:02}"),
                    volume: 1.0,
                    looping: self.effect_loop,
                    cut_ms: EFFECT_CUT_MS,
                    rise_ms: 0,
                }),
                _ => self.count(Unknown::Message(MESSAGE_EFFECT), sink),
            },
            MESSAGE_TEXT_SPEED | MESSAGE_FONT_SIZE => self.commands.push(text_style(code, rest)),
            MESSAGE_MUSIC_STOP => {
                self.track = 0;
                self.commands.push(Command::MusicStop {
                    fade: seconds(rest.get(1).copied().unwrap_or(0)),
                });
            }
            MESSAGE_MOVIE => match rest.get(1).and_then(|&name| self.data(name)) {
                Some(name) => return self.tag(&format!("<movie src='{name}'>"), sink),
                None => self.count(Unknown::Message(MESSAGE_MOVIE), sink),
            },
            MESSAGE_TAG_NAME | MESSAGE_TAG_ATTRIBUTE | MESSAGE_TAG_RUN => {
                return self.build_tag(code, rest, sink);
            }
            MESSAGE_SLIDE_CHARACTER..=MESSAGE_SLIDE_RUN => return self.slide(code, rest, sink),
            MESSAGE_SPEAKER => match rest.get(1).and_then(|&name| self.data(name)) {
                Some(name) => self.commands.push(Command::Speaker { name }),
                None => self.count(Unknown::Message(MESSAGE_SPEAKER), sink),
            },
            MESSAGE_LABEL => match rest.get(1).and_then(|&name| self.data(name)) {
                Some(name) => self.commands.push(Command::Label { name }),
                None => self.count(Unknown::Message(MESSAGE_LABEL), sink),
            },
            MESSAGE_VOICE => match rest.get(1).and_then(|&name| self.data(name)) {
                Some(name) => self.commands.push(Command::Voice { name }),
                None => self.count(Unknown::Message(MESSAGE_VOICE), sink),
            },
            other => self.count(Unknown::Message(other), sink),
        }
        None
    }
}

/// The draw depth of the slot at page x `x`, if a slot stands there.
///
/// The PC draws the `chara` layers by their world z, the larger behind (`0x620ee0`'s depth key, sorted by
/// `0x620b80`), and a slot's z comes from its row of the table.
#[must_use]
pub fn slot_depth(x: f32) -> Option<f32> {
    SLOT_X
        .iter()
        .zip(SLOT_Z)
        .find(|&(&slot, _)| (f32::from(slot) - x).abs() < 0.5)
        .map(|(_, z)| f32::from(z))
}

/// The full-screen movies the script can play: each `MALIE_MOVIE` call's name, sorted and without repeats.
///
/// The script function sends each name as message 240, which runs as a `<movie src>` tag. Each call site pushes its
/// name as a string constant just before the call (`push0; pstr <name>; callid MALIE_MOVIE`,
/// research/feature-gaps.md). The `push0` tells the three `pstr` widths apart, as a byte inside a wider operand can read as a shorter `pstr`.
///
/// # Errors
/// A call site with no string constant just before it, by its `VM_CODE` offset.
pub fn movie_sources(exec: &Exec) -> Result<Vec<String>, String> {
    const CALL_ID: u8 = 0x2D;
    const PUSH_0: u8 = 0x0F;
    let Some(movie) = exec.function("MALIE_MOVIE") else {
        return Ok(Vec::new());
    };
    let call: Vec<u8> = std::iter::once(CALL_ID)
        .chain(movie.id.to_le_bytes())
        .collect();
    let code = &exec.code;
    let mut sources = BTreeSet::new();
    for (at, _) in code
        .windows(call.len())
        .enumerate()
        .filter(|(_, window)| *window == call)
    {
        let offset = |opcode: u8, len: usize| {
            let site = code.get(at.checked_sub(len + 1)?..at)?;
            let [PUSH_0, pstr, operand @ ..] = site else {
                return None;
            };
            (*pstr == opcode).then(|| {
                operand
                    .iter()
                    .rev()
                    .fold(0, |value, &byte| value << 8 | u32::from(byte))
            })
        };
        let name = offset(0x09, 2)
            .or_else(|| offset(0x0A, 3))
            .or_else(|| offset(0x0C, 5))
            .and_then(|offset| exec.data_utf16(offset))
            .map(|units| String::from_utf16_lossy(&units))
            .filter(|name| !name.is_empty())
            .ok_or_else(|| {
                format!("MALIE_MOVIE call at code offset {at:#x} has no string constant before it")
            })?;
        sources.insert(name);
    }
    Ok(sources.into_iter().collect())
}

/// Track `track`'s file, as the PC names it: `%02d` below 100, `%d` from there (`0x627320`).
fn track_name(track: u32) -> String {
    format!("{track:02}")
}

/// A message's fade in ms as the `fade-time` seconds [`Command::Sound`] carries.
#[expect(clippy::cast_precision_loss, reason = "fades are a few thousand ms")]
fn seconds(ms: u32) -> f32 {
    ms as f32 / 1000.0
}

impl<S: Sink> vm::Natives<S> for Natives<'_> {
    type Wait = Wait;

    fn call(&mut self, function: &Function, args: &[u32], sink: &mut S) -> Outcome<Wait> {
        let data_len = u32::try_from(self.exec.data.len()).unwrap_or(u32::MAX);
        self.arguments.clear();
        self.arguments.extend(
            args.iter()
                .map(|&value| match value.checked_sub(DATA_BASE) {
                    Some(offset) if offset < data_len => Arg::Data(offset),
                    _ => Arg::Int(value),
                }),
        );
        sink.event(&Event::Native {
            name: &function.name,
            args: &self.arguments,
        });
        let first = args.first().copied().unwrap_or(0);
        let mut outcome = Outcome {
            value: 0,
            wait: None,
        };
        match (function.name.as_str(), args) {
            ("tag", [text, ..]) => {
                if let Some(text) = self.data(*text) {
                    outcome.wait = self.tag(&text, sink);
                }
            }
            ("qj_flag", _) => outcome.value = first,
            ("System_GetScreen", _) => outcome.value = 0x5000_0000 | first,
            ("MalieSystem_OpenDialog", _) => outcome.wait = Some(Wait::Dialog(first)),
            ("MalieSystem_Menu_disable", _) => self.menu_disabled = true,
            ("MalieSystem_Menu_enable", _) => self.menu_disabled = false,
            ("System_GetResult", _) => {
                outcome.value = std::mem::take(&mut self.result);
                let Some(options) = self.shown.take() else {
                    return outcome;
                };
                let enabled = |picked: &u32| {
                    options
                        .get(*picked as usize)
                        .is_some_and(|option| option.word & OPTION_ENABLED != 0)
                };
                let Some(picked) = self.picks.next().filter(enabled) else {
                    self.unanswered = Some(
                        (0..)
                            .zip(&options)
                            .filter(|&(_, option)| option.word & OPTION_ENABLED != 0)
                            .map(|(pick, _)| pick)
                            .collect(),
                    );
                    self.shown = Some(options);
                    outcome.wait = Some(Wait::Unanswered);
                    return outcome;
                };
                let count = u32::try_from(options.len()).unwrap_or(u32::MAX);
                sink.event(&Event::Choice { count, picked });
                outcome.value = picked;
            }
            ("FrameLayer_SendMessage", [_, code, rest @ ..]) => {
                outcome.wait = self.message(*code, rest, sink);
            }
            _ => self.count(Unknown::Native(function.name.clone()), sink),
        }
        outcome
    }
}
