//! `.tf` sidecars: how a picture is framed on a 16:9 screen and on a 4:3 one. Each line is `<aspect>,<transform
//! list>`, for example `16:9,translate(0 48)`.

use crate::TextError;

/// `p' = scale * p + offset` per axis, in the picture's layout units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub scale: [f32; 2],
    pub offset: [f32; 2],
}

impl Transform {
    pub const IDENTITY: Self = Self {
        scale: [1.0, 1.0],
        offset: [0.0, 0.0],
    };

    /// A list applies right to left, as in SVG.
    fn then(self, op: &str, args: &[f32]) -> Option<Self> {
        let Self { scale, offset } = self;
        match (op, args) {
            ("scale", &[s]) => Some(Self {
                scale: [scale[0] * s, scale[1] * s],
                offset,
            }),
            ("scale", &[x, y]) => Some(Self {
                scale: [scale[0] * x, scale[1] * y],
                offset,
            }),
            ("translate", &[x, y]) => Some(Self {
                scale,
                offset: [
                    scale[0].mul_add(x, offset[0]),
                    scale[1].mul_add(y, offset[1]),
                ],
            }),
            _ => None,
        }
    }
}

/// The PC game drops a whole list that names any other operation and applies identity.
const PC_OPERATIONS: [&str; 6] = ["matrix", "translate", "scale", "rotate", "skewX", "skewY"];

pub fn parse(line: usize, text: &str) -> Result<Transform, TextError> {
    let bad = TextError {
        line,
        what: "bad transform",
    };
    let mut operations = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let (op, tail) = rest.split_once('(').ok_or(bad)?;
        let (args, tail) = tail.split_once(')').ok_or(bad)?;
        let args: Vec<f32> = args
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|arg| !arg.is_empty())
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| bad)?;
        operations.push((op.trim(), args));
        rest = tail.trim_start();
    }
    if operations.iter().any(|(op, _)| !PC_OPERATIONS.contains(op)) {
        return Ok(Transform::IDENTITY);
    }
    operations
        .iter()
        .try_fold(Transform::IDENTITY, |transform, (op, args)| {
            transform.then(op, args)
        })
        .ok_or(TextError {
            line,
            what: "unread transform",
        })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Aspect {
    /// 16:9: an 800x450 cut of the 800x600 page.
    #[default]
    Wide,
    /// 4:3: the whole page.
    Standard,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Framing {
    pub wide: Transform,
    pub standard: Transform,
}

#[must_use]
pub fn sidecar(path: &str) -> String {
    let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
    format!("{stem}.tf")
}

impl Framing {
    pub fn parse(bytes: &[u8]) -> Result<Self, TextError> {
        let mut wide = None;
        let mut standard = None;
        for (line, text) in crate::lines(bytes)? {
            if text.is_empty() {
                continue;
            }
            let (aspect, transform) = text.split_once(',').ok_or(TextError {
                line,
                what: "missing the aspect",
            })?;
            let slot = match aspect {
                "16:9" => &mut wide,
                "4:3" => &mut standard,
                _ => {
                    return Err(TextError {
                        line,
                        what: "unknown aspect",
                    });
                }
            };
            if slot.replace(parse(line, transform)?).is_some() {
                return Err(TextError {
                    line,
                    what: "repeated aspect",
                });
            }
        }
        let missing = TextError {
            line: 0,
            what: "missing the 16:9 or 4:3 line",
        };
        Ok(Self {
            wide: wide.ok_or(missing)?,
            standard: standard.ok_or(missing)?,
        })
    }
}
