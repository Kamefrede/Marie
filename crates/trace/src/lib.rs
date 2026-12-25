pub mod drawlist;

use std::fmt::Write as _;
use std::io;

/// A plain integer, or a `VM_DATA` constant named by its byte offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arg {
    Int(u32),
    Data(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitKind {
    Key,
    Time,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event<'a> {
    Label {
        name: &'a str,
    },
    /// The FNV-1a 64 hash of the message's UTF-16LE bytes, never its text.
    Msg {
        index: u32,
        hash: u64,
    },
    /// Opcode `0x2D`. `start` is the engine time in us of the PC game's step that the call models, when that is not
    /// its frame's time.
    Call {
        name: &'a str,
        start: Option<u64>,
    },
    DialogCall {
        name: &'a str,
        start: Option<u64>,
    },
    Native {
        name: &'a str,
        args: &'a [Arg],
    },
    Tag {
        name: &'a str,
        attrs: &'a [(&'a str, &'a str)],
    },
    Wait {
        begin: bool,
        kind: WaitKind,
        ms: Option<u32>,
    },
    Choice {
        count: u32,
        picked: u32,
    },
    /// Picture change `change` started `frames` frames late because its pictures were not in memory yet.
    LateStart {
        change: u32,
        frames: u32,
    },
    /// `start` is in us, after any window hide.
    Sweep {
        start: u64,
    },
    /// `start` is in us.
    Window {
        start: u64,
        shown: bool,
    },
    /// `channel` is `se`, `music` or `voice`.
    Audio {
        channel: &'a str,
        src: Option<&'a str>,
        volume: Option<f32>,
        fade: Option<f32>,
    },
    Unknown {
        kind: &'a str,
        name: &'a str,
    },
    Missing {
        kind: &'a str,
        error: &'a str,
    },
    /// A picture or mask no archive holds, drawn the way the PC game draws its absence.
    Fallback {
        kind: &'a str,
        name: &'a str,
    },
}

pub trait Sink {
    fn event(&mut self, event: &Event<'_>);
}

#[must_use]
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The first write error is kept and reported by [`Writer::finish`]. Later events are dropped.
pub struct Writer<W: io::Write> {
    out: W,
    seq: u64,
    t: u64,
    f: u64,
    line: String,
    error: Option<io::Error>,
}

impl<W: io::Write> Writer<W> {
    pub fn new(out: W, fields: &[(&str, &str)]) -> Self {
        let mut writer = Self {
            out,
            seq: 0,
            t: 0,
            f: 0,
            line: String::new(),
            error: None,
        };
        writer.line.push_str("{\"v\":1");
        for (key, value) in fields {
            writer.line.push(',');
            string(&mut writer.line, key);
            writer.line.push(':');
            string(&mut writer.line, value);
        }
        writer.line.push_str("}\n");
        writer.flush_line();
        writer
    }

    /// `t` is in ms.
    pub const fn set_time(&mut self, t: u64, f: u64) {
        self.t = t;
        self.f = f;
    }

    pub fn finish(mut self) -> io::Result<W> {
        if let Some(error) = self.error.take() {
            return Err(error);
        }
        self.out.flush()?;
        Ok(self.out)
    }

    fn flush_line(&mut self) {
        if self.error.is_none()
            && let Err(error) = self.out.write_all(self.line.as_bytes())
        {
            self.error = Some(error);
        }
        self.line.clear();
    }
}

impl<W: io::Write> Sink for Writer<W> {
    fn event(&mut self, event: &Event<'_>) {
        let line = &mut self.line;
        let _ = write!(
            line,
            "{{\"seq\":{},\"t\":{},\"f\":{},\"k\":",
            self.seq, self.t, self.f
        );
        match *event {
            Event::Label { name } => {
                line.push_str("\"label\",\"name\":");
                string(line, name);
            }
            Event::Msg { index, hash } => {
                let _ = write!(line, "\"msg\",\"index\":{index},\"hash\":\"{hash:016x}\"");
            }
            Event::Call { name, start } => call(line, "call", name, start),
            Event::DialogCall { name, start } => call(line, "dialog_call", name, start),
            Event::Native { name, args } => {
                line.push_str("\"native\",\"name\":");
                string(line, name);
                native_args(line, args);
            }
            Event::Tag { name, attrs } => {
                line.push_str("\"tag\",\"name\":");
                string(line, name);
                tag_attrs(line, attrs);
            }
            Event::Wait { begin, kind, ms } => {
                let phase = if begin { "begin" } else { "end" };
                let kind = match kind {
                    WaitKind::Key => "key",
                    WaitKind::Time => "time",
                };
                let _ = write!(line, "\"wait\",\"phase\":\"{phase}\",\"kind\":\"{kind}\"");
                if let Some(ms) = ms {
                    let _ = write!(line, ",\"ms\":{ms}");
                }
            }
            Event::Choice { count, picked } => {
                let _ = write!(line, "\"choice\",\"count\":{count},\"picked\":{picked}");
            }
            Event::LateStart { change, frames } => {
                let _ = write!(
                    line,
                    "\"late_start\",\"change\":{change},\"frames\":{frames}"
                );
            }
            Event::Sweep { start } => {
                let _ = write!(line, "\"sweep\",\"start_us\":{start}");
            }
            Event::Window { start, shown } => {
                let _ = write!(line, "\"window\",\"start_us\":{start},\"shown\":{shown}");
            }
            Event::Audio {
                channel,
                src,
                volume,
                fade,
            } => {
                line.push_str("\"audio\",\"channel\":");
                string(line, channel);
                if let Some(src) = src {
                    line.push_str(",\"src\":");
                    string(line, src);
                }
                if let Some(volume) = volume {
                    let _ = write!(line, ",\"volume\":{volume}");
                }
                if let Some(fade) = fade {
                    let _ = write!(line, ",\"fade\":{fade}");
                }
            }
            Event::Unknown { kind, name } => {
                line.push_str("\"unknown\",\"kind\":");
                string(line, kind);
                line.push_str(",\"name\":");
                string(line, name);
            }
            Event::Missing { kind, error } => {
                line.push_str("\"missing\",\"kind\":");
                string(line, kind);
                line.push_str(",\"error\":");
                string(line, error);
            }
            Event::Fallback { kind, name } => {
                line.push_str("\"fallback\",\"kind\":");
                string(line, kind);
                line.push_str(",\"name\":");
                string(line, name);
            }
        }
        line.push_str("}\n");
        self.seq += 1;
        self.flush_line();
    }
}

fn call(line: &mut String, kind: &str, name: &str, start: Option<u64>) {
    let _ = write!(line, "\"{kind}\",\"name\":");
    string(line, name);
    if let Some(start) = start {
        let _ = write!(line, ",\"start_us\":{start}");
    }
}

fn native_args(line: &mut String, args: &[Arg]) {
    line.push_str(",\"args\":[");
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            line.push(',');
        }
        let _ = match arg {
            Arg::Int(value) => write!(line, "{value}"),
            Arg::Data(offset) => write!(line, "{{\"data\":{offset}}}"),
        };
    }
    line.push(']');
}

fn tag_attrs(line: &mut String, attrs: &[(&str, &str)]) {
    line.push_str(",\"attrs\":{");
    for (i, (key, value)) in attrs.iter().enumerate() {
        if i > 0 {
            line.push(',');
        }
        string(line, key);
        line.push(':');
        string(line, value);
    }
    line.push('}');
}

fn string(line: &mut String, text: &str) {
    line.push('"');
    for c in text.chars() {
        match c {
            '"' => line.push_str("\\\""),
            '\\' => line.push_str("\\\\"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(line, "\\u{:04x}", u32::from(c));
            }
            c => line.push(c),
        }
    }
    line.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_header_and_numbered_events() {
        let mut writer = Writer::new(Vec::new(), &[("producer", "marie")]);
        writer.set_time(33, 1);
        writer.event(&Event::Native {
            name: "tag",
            args: &[Arg::Data(4), Arg::Int(7)],
        });
        writer.event(&Event::Tag {
            name: "cg",
            attrs: &[("src", "a\"b")],
        });
        let text = String::from_utf8(writer.finish().unwrap()).unwrap();
        assert_eq!(
            text,
            "{\"v\":1,\"producer\":\"marie\"}\n\
             {\"seq\":0,\"t\":33,\"f\":1,\"k\":\"native\",\"name\":\"tag\",\"args\":[{\"data\":4},7]}\n\
             {\"seq\":1,\"t\":33,\"f\":1,\"k\":\"tag\",\"name\":\"cg\",\"attrs\":{\"src\":\"a\\\"b\"}}\n"
        );
    }

    #[test]
    fn writes_a_choice_anchor() {
        let mut writer = Writer::new(Vec::new(), &[]);
        writer.event(&Event::Choice {
            count: 4,
            picked: 3,
        });
        let text = String::from_utf8(writer.finish().unwrap()).unwrap();
        assert!(
            text.ends_with("\"k\":\"choice\",\"count\":4,\"picked\":3}\n"),
            "{text}"
        );
    }

    #[test]
    fn fnv1a64_matches_the_reference_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
