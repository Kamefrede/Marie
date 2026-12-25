//! The save format, little-endian: `MRSV`, a `u32` version, then the fields in [`Save`]'s order. Strings and lists
//! carry a `u32` length, options a `0`/`1` byte.

use natives::{ChoiceOption, Command, Curve, LayerSource, Record};

pub mod behind;
pub mod dir;
pub mod slot;
pub mod system;

const MAGIC: &[u8; 4] = b"MRSV";
pub const VERSION: u32 = 33;

/// `prefix` is the save's first 16 bytes or more.
#[must_use]
pub fn loads(prefix: &[u8], script: u64) -> bool {
    prefix.len() >= 16
        && prefix[..4] == *MAGIC
        && prefix[4..8] == VERSION.to_le_bytes()
        && prefix[8..16] == script.to_le_bytes()
}

pub const LOG_CAP: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogEntry {
    /// In arrival order.
    pub messages: Vec<u32>,
    pub speaker: Option<String>,
    pub voices: Vec<String>,
    /// Message 173's text flags.
    pub flags: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    /// A hash of what `vm` and the message indices point into.
    pub script: u64,
    pub frame: u64,
    pub vm: vm::State,
    pub natives: natives::State,
    pub page: Vec<u32>,
    /// The records shown, then the records up to the end of the segment they are in.
    pub reveal: [u32; 2],
    pub speaker: Option<String>,
    /// Oldest first.
    pub log: Vec<LogEntry>,
    pub voices: Vec<String>,
    pub voice: Option<String>,
    /// The commands that rebuild the screen and the music, in order, each with the engine time in µs it started at.
    /// Durations are 0 except for a `<layer>` move, which a load continues from its start.
    pub scene: Vec<(Command, u64)>,
}

impl Save {
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut out = Writer(MAGIC.to_vec());
        out.u32(VERSION);
        out.u64(self.script);
        out.u64(self.frame);
        out.bytes(&self.vm.memory);
        out.u32s(&self.vm.stack);
        out.u32(self.vm.ip);
        out.u32(self.vm.sp);
        out.u32(self.vm.fp);
        for list in [&self.natives.options, &self.natives.shown] {
            out.option(list.as_ref(), |out, list| out.choice_options(list));
        }
        out.option(self.natives.unanswered.as_ref(), |out, list| out.u32s(list));
        out.u32(self.natives.track);
        out.0.push(u8::from(self.natives.effect_loop));
        out.len(self.natives.records.len());
        for record in &self.natives.records {
            out.str(&record.name);
            out.option(record.slot.as_ref(), |out, x| {
                out.0.extend_from_slice(&x.to_le_bytes());
            });
            out.option(record.dress.as_deref(), Writer::str);
        }
        out.u32s(&self.page);
        out.u32s(&self.reveal);
        out.option(self.speaker.as_ref(), |out, name| out.str(name));
        out.len(self.log.len());
        for entry in &self.log {
            out.u32s(&entry.messages);
            out.option(entry.speaker.as_deref(), Writer::str);
            out.strs(&entry.voices);
            out.0.push(entry.flags);
        }
        out.strs(&self.voices);
        out.option(self.voice.as_deref(), Writer::str);
        out.len(self.scene.len());
        for (command, start) in &self.scene {
            out.command(command)?;
            out.u64(*start);
        }
        Ok(out.0)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut input = Reader(bytes);
        if input.take(4)? != MAGIC {
            return Err("not a save".into());
        }
        let version = input.u32()?;
        if version != VERSION {
            return Err(format!(
                "save version {version}, this build reads {VERSION}"
            ));
        }
        let script = input.u64()?;
        let frame = input.u64()?;
        let vm = vm::State {
            memory: input.bytes()?,
            stack: input.u32s()?,
            ip: input.u32()?,
            sp: input.u32()?,
            fp: input.u32()?,
        };
        let natives = natives::State {
            options: input.option(Reader::choice_options)?,
            shown: input.option(Reader::choice_options)?,
            unanswered: input.option(Reader::u32s)?,
            track: input.u32()?,
            effect_loop: input.flag()?,
            records: {
                let count = input.u32()?;
                (0..count)
                    .map(|_| {
                        Ok(Record {
                            name: input.str()?,
                            slot: input.option(|input| {
                                Ok(i16::from_le_bytes(
                                    input.take(2)?.try_into().map_err(|_| "short slot")?,
                                ))
                            })?,
                            dress: input.option(Reader::str)?,
                        })
                    })
                    .collect::<Result<_, String>>()?
            },
        };
        let page = input.u32s()?;
        let reveal = input
            .u32s()?
            .try_into()
            .map_err(|_| "the reveal is not two record counts".to_string())?;
        let speaker = input.option(Reader::str)?;
        let log = input.log()?;
        let voices = input.strs()?;
        let voice = input.option(Reader::str)?;
        let count = input.u32()?;
        let scene = (0..count)
            .map(|_| Ok((input.command()?, input.u64()?)))
            .collect::<Result<_, String>>()?;
        if !input.0.is_empty() {
            return Err(format!("{} bytes after the save", input.0.len()));
        }
        Ok(Self {
            script,
            frame,
            vm,
            natives,
            page,
            reveal,
            speaker,
            log,
            voices,
            voice,
            scene,
        })
    }
}

struct Writer(Vec<u8>);

impl Writer {
    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }

    fn len(&mut self, len: usize) {
        self.u32(u32::try_from(len).unwrap_or(u32::MAX));
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.len(bytes.len());
        self.0.extend_from_slice(bytes);
    }

    fn str(&mut self, text: &str) {
        self.bytes(text.as_bytes());
    }

    fn strs(&mut self, values: &[String]) {
        self.len(values.len());
        for value in values {
            self.str(value);
        }
    }

    fn u32s(&mut self, values: &[u32]) {
        self.len(values.len());
        for value in values {
            self.u32(*value);
        }
    }

    fn choice_options(&mut self, options: &[ChoiceOption]) {
        self.len(options.len());
        for option in options {
            self.u32(option.word);
            self.str(&option.text);
        }
    }

    fn layer_source(&mut self, src: &LayerSource) {
        match src {
            LayerSource::Picture(src) => {
                self.0.push(0);
                self.str(src);
            }
            LayerSource::Chara {
                name,
                expression,
                dress,
            } => {
                self.0.push(1);
                self.str(name);
                self.str(expression);
                self.option(dress.as_deref(), Self::str);
            }
        }
    }

    fn option<T: ?Sized>(&mut self, value: Option<&T>, write: impl FnOnce(&mut Self, &T)) {
        self.0.push(u8::from(value.is_some()));
        if let Some(value) = value {
            write(self, value);
        }
    }

    fn command(&mut self, command: &Command) -> Result<(), String> {
        match command {
            Command::Cg {
                src,
                mask,
                ms,
                hide,
                // A standing `<cg>` holds no transition, so a save never holds a shade.
                shade: _,
            } => {
                self.0.push(0);
                self.str(src);
                self.option(mask.as_deref(), Self::str);
                self.u32(*ms);
                self.0.push(u8::from(*hide));
            }
            Command::Layer {
                parent,
                id,
                src,
                position,
                center,
                scale,
                rotate,
                opacity,
                ms,
                accel,
                mask,
            } => {
                self.0.push(1);
                self.option(parent.as_deref(), Self::str);
                self.str(id);
                self.option(src.as_ref(), Self::layer_source);
                for point in [position, center] {
                    self.option(point.as_ref(), |out, [x, y]| {
                        out.f32(*x);
                        out.f32(*y);
                    });
                }
                for value in [scale, rotate, opacity] {
                    self.option(value.as_ref(), |out, value| out.f32(*value));
                }
                self.u32(*ms);
                self.0.extend_from_slice(&accel.to_le_bytes());
                self.option(mask.as_deref(), Self::str);
            }
            Command::Char {
                name,
                dress,
                expression,
                place,
                ms,
            } => {
                self.0.push(2);
                self.str(name);
                self.option(dress.as_deref(), Self::str);
                self.str(expression);
                self.option(place.as_ref(), |out, x| out.f32(*x));
                self.u32(*ms);
            }
            Command::Sound { src, volume, fade } => {
                self.0.push(3);
                self.option(src.as_deref(), Self::str);
                self.option(volume.as_ref(), |out, volume| out.f32(*volume));
                self.f32(*fade);
            }
            Command::MessageAlign { flags } => {
                self.0.push(4);
                self.0.push(*flags);
            }
            Command::MessageFrame { src, visible } => {
                self.0.push(5);
                self.option(src.as_deref(), Self::str);
                self.option(visible.as_ref(), |out, visible| {
                    out.0.push(u8::from(*visible));
                });
            }
            Command::MessageColor { color } => {
                self.0.push(6);
                self.str(color);
            }
            Command::Filter { character, text } => {
                self.0.push(7);
                self.0.push(u8::from(*character));
                self.str(text);
            }
            Command::TextSpeed { ms } => {
                self.0.push(10);
                self.option(ms.as_ref(), |out, ms| out.u32(*ms));
            }
            Command::FontSize { size } => {
                self.0.push(11);
                self.option(size.as_ref(), |out, size| out.u32(*size));
            }
            Command::Camera { .. } => self.camera(command),
            Command::Se { .. } => self.effect(command),
            other => return Err(format!("not a screen command: {other:?}")),
        }
        Ok(())
    }

    fn effect(&mut self, effect: &Command) {
        let Command::Se {
            src,
            volume,
            looping,
            cut_ms,
            rise_ms,
        } = effect
        else {
            return;
        };
        self.0.push(9);
        self.str(src);
        self.f32(*volume);
        self.0.push(u8::from(*looping));
        self.u32(*cut_ms);
        self.u32(*rise_ms);
    }

    fn camera(&mut self, camera: &Command) {
        let Command::Camera {
            position,
            zoom,
            rotate,
            ms,
            curve,
        } = camera
        else {
            return;
        };
        self.0.push(8);
        self.option(position.as_ref(), |out, [x, y]| {
            out.f32(*x);
            out.f32(*y);
        });
        self.option(zoom.as_ref(), |out, zoom| out.f32(*zoom));
        self.option(rotate.as_ref(), |out, rotate| out.f32(*rotate));
        self.u32(*ms);
        self.0.push(match curve {
            Curve::Linear => 0,
            Curve::OutSine => 1,
            Curve::InSine => 2,
            Curve::InOutSine => 3,
        });
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        if self.0.len() < count {
            return Err("the save ends early".into());
        }
        let (head, rest) = self.0.split_at(count);
        self.0 = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn flag(&mut self) -> Result<bool, String> {
        match self.take(1)?[0] {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(format!("flag byte {other}")),
        }
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn point(&mut self) -> Result<[f32; 2], String> {
        Ok([self.f32()?, self.f32()?])
    }

    fn bytes(&mut self) -> Result<Vec<u8>, String> {
        let len = self.u32()? as usize;
        Ok(self.take(len)?.to_vec())
    }

    fn str(&mut self) -> Result<String, String> {
        String::from_utf8(self.bytes()?).map_err(|error| error.to_string())
    }

    fn u32s(&mut self) -> Result<Vec<u32>, String> {
        let len = self.u32()? as usize;
        if self.0.len() / 4 < len {
            return Err("the save ends early".into());
        }
        (0..len).map(|_| self.u32()).collect()
    }

    fn strs(&mut self) -> Result<Vec<String>, String> {
        let len = self.u32()? as usize;
        if self.0.len() / 4 < len {
            return Err("the save ends early".into());
        }
        (0..len).map(|_| self.str()).collect()
    }

    fn log(&mut self) -> Result<Vec<LogEntry>, String> {
        let count = self.u32()? as usize;
        if count > LOG_CAP {
            return Err(format!("{count} log entries, the log holds {LOG_CAP}"));
        }
        (0..count)
            .map(|at| {
                let entry = LogEntry {
                    messages: self.u32s()?,
                    speaker: self.option(Self::str)?,
                    voices: self.strs()?,
                    flags: self.take(1)?[0],
                };
                if entry.messages.is_empty() {
                    return Err(format!("log entry {at} has no text"));
                }
                Ok(entry)
            })
            .collect()
    }

    fn choice_options(&mut self) -> Result<Vec<ChoiceOption>, String> {
        let len = self.u32()? as usize;
        if self.0.len() / 8 < len {
            return Err("the save ends early".into());
        }
        (0..len)
            .map(|_| {
                Ok(ChoiceOption {
                    word: self.u32()?,
                    text: self.str()?,
                })
            })
            .collect()
    }

    fn layer_source(&mut self) -> Result<LayerSource, String> {
        let tag = self.take(1)?[0];
        Ok(match tag {
            0 => LayerSource::Picture(self.str()?),
            1 => LayerSource::Chara {
                name: self.str()?,
                expression: self.str()?,
                dress: self.option(Self::str)?,
            },
            other => return Err(format!("layer source tag {other}")),
        })
    }

    fn option<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        if self.flag()? {
            read(self).map(Some)
        } else {
            Ok(None)
        }
    }

    fn command(&mut self) -> Result<Command, String> {
        let tag = self.take(1)?[0];
        Ok(match tag {
            0 => Command::Cg {
                src: self.str()?,
                mask: self.option(Self::str)?,
                ms: self.u32()?,
                hide: self.flag()?,
                shade: false,
            },
            1 => Command::Layer {
                parent: self.option(Self::str)?,
                id: self.str()?,
                src: self.option(Self::layer_source)?,
                position: self.option(Self::point)?,
                center: self.option(Self::point)?,
                scale: self.option(Self::f32)?,
                rotate: self.option(Self::f32)?,
                opacity: self.option(Self::f32)?,
                ms: self.u32()?,
                accel: i8::from_le_bytes([self.take(1)?[0]]),
                mask: self.option(Self::str)?,
            },
            2 => Command::Char {
                name: self.str()?,
                dress: self.option(Self::str)?,
                expression: self.str()?,
                place: self.option(Self::f32)?,
                ms: self.u32()?,
            },
            3 => Command::Sound {
                src: self.option(Self::str)?,
                volume: self.option(Self::f32)?,
                fade: self.f32()?,
            },
            4 => Command::MessageAlign {
                flags: self.take(1)?[0],
            },
            5 => Command::MessageFrame {
                src: self.option(Self::str)?,
                visible: self.option(Self::flag)?,
            },
            6 => Command::MessageColor { color: self.str()? },
            7 => Command::Filter {
                character: self.flag()?,
                text: self.str()?,
            },
            8 => Command::Camera {
                position: self.option(Self::point)?,
                zoom: self.option(Self::f32)?,
                rotate: self.option(Self::f32)?,
                ms: self.u32()?,
                curve: match self.take(1)?[0] {
                    0 => Curve::Linear,
                    1 => Curve::OutSine,
                    2 => Curve::InSine,
                    3 => Curve::InOutSine,
                    other => return Err(format!("camera curve {other}")),
                },
            },
            9 => Command::Se {
                src: self.str()?,
                volume: self.f32()?,
                looping: self.flag()?,
                cut_ms: self.u32()?,
                rise_ms: self.u32()?,
            },
            10 => Command::TextSpeed {
                ms: self.option(Self::u32)?,
            },
            11 => Command::FontSize {
                size: self.option(Self::u32)?,
            },
            other => return Err(format!("command tag {other}")),
        })
    }
}
