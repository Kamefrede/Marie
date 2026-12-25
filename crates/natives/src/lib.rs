//! The script's natives: `tag` strings and `FrameLayer_SendMessage` codes become [`Command`]s and waits. What the
//! scene does not take is counted in [`Natives::unknown`].
//!
//! In the comments, "the PC" is the original Windows game, whose script engine this crate follows.

mod tag;

use std::collections::{BTreeMap, BTreeSet};

use format::exec::{Exec, Function};
use trace::{Arg, Event, Sink};
use vm::{DATA_BASE, Outcome};

const MESSAGE_PAGE: u32 = 220;
const MESSAGE_PAUSE: u32 = 221;
const MESSAGE_WAIT: u32 = 106;
const MESSAGE_APPEND: u32 = 224;
const MESSAGE_CLEAR: u32 = 222;
const MESSAGE_OUT: u32 = 223;
/// The PC plays a voice line on this message, not on the `07 08` name in the text.
const MESSAGE_VOICE: u32 = 142;
const MESSAGE_MUSIC: u32 = 140;
const MESSAGE_SPEAKER: u32 = 172;
const MESSAGE_MUSIC_STOP: u32 = 141;
const MESSAGE_EFFECT: u32 = 143;
const MESSAGE_EFFECT_LOOP: u32 = 182;
const EFFECT_CUT_MS: u32 = 300;
const CG_DEFAULT_MS: u32 = 1000;
const CHARCLEAR_DEFAULT_MS: u32 = 500;
const MESSAGE_ALIGN: u32 = 173;
const MESSAGE_CHOICE_OPEN: u32 = 115;
const MESSAGE_CHOICE_OPTION: u32 = 116;
const MESSAGE_CHOICE_SHOW: u32 = 117;
/// `main@title` sends 157 before it reads `System_GetResult`. `MALIE_END` sends 1000 and never returns.
const MESSAGE_TITLE_POINT: u32 = 157;
const MESSAGE_SCENARIO_END: u32 = 1000;
const MESSAGE_LABEL: u32 = 250;
const OPTION_ENABLED: u32 = 0x1_0000;
const MESSAGE_MOVIE: u32 = 240;
const MESSAGE_CG_FILTER: u32 = 190;
const MESSAGE_CHAR_FILTER: u32 = 191;
/// A tag built in pieces: 230 names it, 231 adds an attribute and 232 runs it.
const MESSAGE_TAG_NAME: u32 = 230;
const MESSAGE_TAG_ATTRIBUTE: u32 = 231;
const MESSAGE_TAG_RUN: u32 = 232;
/// A first argument above 0 types the text at the second's ms per glyph. 0 goes back to the player's speed.
const MESSAGE_TEXT_SPEED: u32 = 104;
const MESSAGE_FONT_SIZE: u32 = 105;

/// Messages 158 to 161 set a character, a slot, an accel and a time in ms for message 162, which slides the character.
const MESSAGE_SLIDE_CHARACTER: u32 = 158;
const MESSAGE_SLIDE_SLOT: u32 = 159;
const MESSAGE_SLIDE_ACCEL: u32 = 160;
const MESSAGE_SLIDE_TIME: u32 = 161;
const MESSAGE_SLIDE_RUN: u32 = 162;
const SLOT_X: [i16; 5] = [-400, 200, 400, 600, 1200];
const SLOT_Z: [i16; 5] = [6, 2, 0, 4, 8];
const SLOTS: u32 = 15;
const SLOT_Y: i16 = 600;
const CHARA_CENTRE: f32 = 400.0;

fn text_style(code: u32, rest: &[u32]) -> Command {
    let first = rest.first().copied().filter(|&first| first != 0);
    if code == MESSAGE_FONT_SIZE {
        return Command::FontSize { size: first };
    }
    Command::TextSpeed {
        ms: first.map(|_| rest.get(1).copied().unwrap_or(0)),
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageBlock {
    /// The screen is captured once the characters' tweens end, and held over every change up to the block's end.
    Open,
    End {
        ms: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wait {
    Key,
    /// In milliseconds.
    Time(u32),
    Dialog(u32),
    /// A choice the picks do not answer. The script holds until [`Natives::answer`].
    Unanswered,
    /// The PC blocks the script inside `<cg>` for at least the transition's `time`.
    Transition,
    Layers,
    Layer {
        parent: Option<String>,
        id: String,
    },
    TitlePoint,
    ScenarioEnd,
    Movie,
    Effect,
}

/// Durations are in milliseconds unless they say otherwise.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// `src` `black` is the solid black screen. Without a `mask` the fade is even.
    Cg {
        src: String,
        mask: Option<String>,
        ms: u32,
        hide: bool,
        shade: bool,
    },
    /// Without an `id`, every story layer under `parent` goes. `parent` is `back`, `chara`, `cutin` or `front`, and
    /// any other value means the story layers.
    LayerClear {
        parent: Option<String>,
        id: Option<String>,
        ms: u32,
    },
    Movie {
        src: String,
    },
    ImageBlock(ImageBlock),
    Scene {
        caption: String,
    },
    /// Page point `center` of the 800x600 page is drawn at `position`, scaled by `scale` and turned `rotate` degrees
    /// clockwise about it. `accel` -1 slows the tweens towards their end, 1 starts them slow and 0 is linear.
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
        mask: Option<String>,
    },
    /// Without a `dress` the character keeps the one it wears, and without a `place` it stays where it stands. The
    /// script does not wait.
    Char {
        name: String,
        dress: Option<String>,
        expression: String,
        place: Option<f32>,
        ms: u32,
    },
    CharClear {
        name: Option<String>,
        ms: u32,
    },
    SlotLeave {
        name: String,
        x: f32,
    },
    Message(u32),
    MessageClear,
    MessageOut,
    /// In ms per glyph from the next segment on. `None` is the player's speed.
    TextSpeed {
        ms: Option<u32>,
    },
    FontSize {
        size: Option<u32>,
    },
    /// The high nibble is vertical and the low one horizontal. It holds until the next message 173.
    MessageAlign {
        flags: u8,
    },
    /// The `<cg>` picture's filter, or the characters'. An empty string clears it. It applies to the pictures shown
    /// and to every later one.
    Filter {
        character: bool,
        text: String,
    },
    Speaker {
        name: String,
    },
    Label {
        name: String,
    },
    Voice {
        name: String,
    },
    /// `volume` 1 is the PC's 100. The replaced effect fades out over `cut_ms` and this one rises over `rise_ms`.
    Se {
        src: String,
        volume: f32,
        looping: bool,
        cut_ms: u32,
        rise_ms: u32,
    },
    /// `volume` 1 is the PC's 100. `fade` is in seconds and linear.
    Sound {
        src: Option<String>,
        volume: Option<f32>,
        fade: f32,
    },
    /// `fade` is in seconds.
    MusicStop {
        fade: f32,
    },
    SeStop {
        ms: u32,
    },
    MessageFrame {
        src: Option<String>,
        visible: Option<bool>,
    },
    MessageColor {
        color: String,
    },
    /// `amplitude` is in pixels, on y for `shake?` and on x for `hshake?`. A `looping` one runs until
    /// [`Command::ShakeStop`] or the next shake.
    Shake {
        amplitude: f32,
        ms: u32,
        vertical: bool,
        looping: bool,
    },
    ShakeStop,
    /// `position` is the page point at the display's centre. `rotate` turns the camera in degrees, so the picture
    /// turns counter-clockwise.
    Camera {
        position: Option<[f32; 2]>,
        zoom: Option<f32>,
        rotate: Option<f32>,
        ms: u32,
        curve: Curve,
    },
    /// `$` in the SVG names the captured screen.
    Effect {
        src: String,
    },
}

impl Command {
    /// Every change inside an `<imgblk>` is instant, since the block's crossfade shows it.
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

/// The PC reads `src` first, and `char-src` only without one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayerSource {
    Picture(String),
    Chara {
        name: String,
        expression: String,
        dress: Option<String>,
    },
}

/// A camera tween's curve by its `accel`: -1 eases out, 1 eases in and 2 does both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Linear,
    OutSine,
    InSine,
    InOutSine,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unknown {
    Tag(String),
    Message(u32),
    Native(String),
}

/// `word` is the id, with `OPTION_ENABLED` when it can be picked. `text` is empty when the argument is not a data
/// string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceOption {
    pub word: u32,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub options: Option<Vec<ChoiceOption>>,
    pub shown: Option<Vec<ChoiceOption>>,
    pub unanswered: Option<Vec<u32>>,
    pub track: u32,
    pub effect_loop: bool,
    pub records: Vec<Record>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    /// The page x a `<char>` without `pl` goes back to. `None` is the centre.
    pub slot: Option<i16>,
    pub dress: Option<String>,
}

#[derive(Clone, Default)]
struct Slide {
    character: Option<String>,
    slot: u32,
    accel: u32,
    ms: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing(Vec<(String, f32)>);

impl Standing {
    #[must_use]
    pub const fn new(standing: Vec<(String, f32)>) -> Self {
        Self(standing)
    }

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

    #[must_use]
    pub fn x_of(&self, name: &str) -> Option<f32> {
        self.0
            .iter()
            .find(|(standing, _)| standing == name)
            .map(|&(_, x)| x)
    }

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
    pub commands: Vec<Command>,
    pub unknown: BTreeMap<Unknown, u32>,
    options: Option<Vec<ChoiceOption>>,
    shown: Option<Vec<ChoiceOption>>,
    picks: std::vec::IntoIter<u32>,
    pub unanswered: Option<Vec<u32>>,
    track: u32,
    effect_loop: bool,
    built: Option<String>,
    slide: Slide,
    pub standing: Standing,
    pub result: u32,
    /// A `<charclear>` or a `<cg>` keeps them. Only a game reset forgets them.
    records: Vec<Record>,
    pub menu_disabled: bool,
}

impl<'a> Natives<'a> {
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

    #[must_use]
    pub fn fresh(&self) -> Self {
        Self {
            picks: self.picks.clone(),
            unknown: self.unknown.clone(),
            ..Self::new(self.exec, Vec::new())
        }
    }

    #[must_use]
    pub fn speculative(&self, picks: Vec<u32>) -> Self {
        Self {
            commands: Vec::new(),
            picks: picks.into_iter(),
            unanswered: None,
            ..self.clone()
        }
    }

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
            // The PC stops every playing effect before it reads the tag. Without a `src` nothing plays.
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
            "imgblk" => self.commands.push(Command::ImageBlock(ImageBlock::Open)),
            "/imgblk" => {
                self.commands
                    .push(Command::ImageBlock(ImageBlock::End { ms: CG_DEFAULT_MS }));
                return Some(Wait::Transition);
            }
            // The PC saves `enable` but never reads it.
            "novel" => {}
            "scene" => self.commands.push(Command::Scene {
                caption: attr("caption").unwrap_or_default().to_owned(),
            }),
            _ => self.count(Unknown::Tag(name.to_owned()), sink),
        }
        None
    }

    fn cg(&mut self, attrs: &[(&str, &str)], sink: &mut impl Sink) -> Option<Wait> {
        let attr = |key| tag::attr(attrs, key);
        let Some(src) = attr("src") else {
            self.count(Unknown::Tag("cg without src".to_owned()), sink);
            return None;
        };
        let ms = attr("time")
            .filter(|time| !time.trim().is_empty())
            .map_or(CG_DEFAULT_MS, tag::seconds);
        self.commands.push(Command::Cg {
            src: src.to_owned(),
            mask: attr("mask")
                .filter(|mask| !mask.is_empty())
                .map(str::to_owned),
            ms,
            // A blank value keeps the default. Any other but `true` is false, the script's misspelt `flase` too.
            hide: attr("msg-hide")
                .is_none_or(|hide| hide.trim().is_empty() || hide.eq_ignore_ascii_case("true")),
            shade: attr("wipe") == Some("shade"),
        });
        (ms > 0).then_some(Wait::Transition)
    }

    /// When another character stands in the slot, the PC fades it out over `tm` (ms) or `time` (seconds), and the
    /// script waits that long.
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

    /// `src` is up to three words: name, expression and dress. With a `position` the PC skips the slot, so no other
    /// character leaves, the script does not wait and the character's own slot stays.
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

    fn keep_slot(&mut self, name: &str, x: f32) {
        let Some(&slot) = SLOT_X
            .iter()
            .find(|&&slot| (f32::from(slot) - x).abs() < 0.5)
        else {
            return;
        };
        self.record(name).slot = Some(slot);
    }

    fn slot_of(&mut self, name: &str) -> Option<f32> {
        self.record(name).slot.map(f32::from)
    }

    fn dress(&mut self, name: &str, dr: Option<&str>) -> Option<String> {
        let record = self.record(name);
        if let Some(dress) = dr {
            record.dress = Some(dress.to_owned());
        }
        record.dress.clone()
    }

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

    /// The PC never reads `opacity` or `src` here, though some strings carry them.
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

    /// Each tag first ends the running shake. Only a plain `shake` makes the script wait for its length.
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
            // Every track loops by default, and the PC does not know the script's misspelt `fadetime`.
            let read_past = (key == "loop" && value == "true") || key == "fadetime";
            if !TAKEN.contains(&key) && !read_past {
                self.count(Unknown::Tag(format!("sound {key}")), sink);
            }
        }
        let number = |key| tag::attr(attrs, key).and_then(|value| value.trim().parse().ok());
        // The PC reads the name as a number, so `3` plays track 03. A name that ends in a letter is a file's.
        let src = tag::attr(attrs, "src")
            .filter(|src| !src.is_empty())
            .map(|src| src.parse().map_or_else(|_| src.to_owned(), track_name));
        // A new track starts at full volume unless the tag gives one, so a fade-out's 0 does not carry over.
        let default = src.as_ref().map(|_| 1.0);
        self.commands.push(Command::Sound {
            src,
            volume: number("volume").or(default),
            fade: tag::attr(attrs, "fade-time").map_or(0.0, |fade| seconds(tag::seconds(fade))),
        });
    }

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

    pub fn end_movie(&mut self, sink: &mut impl Sink) {
        self.tag("<msgframe visibility='visible'>", sink);
    }

    /// An empty `loop` plays the movie once.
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
            rotate: tag::attr(attrs, "rotate").and_then(tag::first_number),
            opacity: number("opacity"),
            ms: tag::attr(attrs, "time").map_or(0, tag::seconds),
            accel,
            mask: tag::attr(attrs, "mask-src")
                .filter(|mask| !mask.is_empty())
                .map(str::to_owned),
        });
    }

    /// `src`, else `char-src`: up to three words, name, expression and dress. A dress is kept in the character's
    /// record, which gives it when there is none.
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

    /// 162 does nothing until 158 names a character. Another character in the slot leaves, and the script waits for
    /// the slide. Accel 2 eases out and 3 in.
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

#[must_use]
pub fn slot_depth(x: f32) -> Option<f32> {
    SLOT_X
        .iter()
        .zip(SLOT_Z)
        .find(|&(&slot, _)| (f32::from(slot) - x).abs() < 0.5)
        .map(|(_, z)| f32::from(z))
}

/// The full-screen movies the script can play, sorted and without repeats.
///
/// A byte inside a wide operand can read as a shorter `pstr`, so the `push0` before it tells the widths apart.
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

fn track_name(track: u32) -> String {
    format!("{track:02}")
}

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
