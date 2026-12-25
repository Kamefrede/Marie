//! `exec.dat`, the compiled script.
//!
//! In file order: variables, the variable memory size, functions, labels, constants, bytecode, the message index and
//! the message table. Counts and sizes are little-endian `u32`s. A name's length covers its terminator.

use std::fmt;
use std::ops::Range;

/// A type-chain kind whose value is an array count.
const ARRAY: u32 = 18;
/// A type-chain kind whose value is an element's bytes.
const ELEMENT: u32 = 6;
/// The bit of a name's length that marks UTF-16LE. Other names are Shift-JIS.
const UTF16: u32 = 0x8000_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Truncated(&'static str),
    TrailingBytes,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated(section) => write!(f, "exec.dat ends inside its {section}"),
            Self::TrailingBytes => f.write_str("exec.dat has bytes after its message table"),
        }
    }
}

impl std::error::Error for Error {}

/// Class 0 is a scenario variable, 3 a global flag and 4 a native function, whose address is its function id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub class: u32,
    pub address: u32,
    pub size: u32,
    /// 1 marks a function whose callers put an argument byte count after the call, read back on return.
    pub convention: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub id: u32,
    /// 0 for a native function.
    pub offset: u32,
}

impl Function {
    #[must_use]
    pub const fn is_native(&self) -> bool {
        self.offset == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    pub offset: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exec {
    pub variables: Vec<Variable>,
    pub memory_size: u32,
    pub functions: Vec<Function>,
    pub labels: Vec<Label>,
    pub data: Vec<u8>,
    pub code: Vec<u8>,
    pub message_index: Vec<Range<u32>>,
    /// UTF-16LE.
    pub messages: Vec<u8>,
}

impl Exec {
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let mut reader = Reader { bytes, at: 0 };

        let count = reader.u32("variable table")?;
        let mut variables = Vec::new();
        for _ in 0..count {
            let name = reader.name("variable table")?;
            let mut size = 1u32;
            let mut element = 0;
            loop {
                let kind = reader.u32("variable table")?;
                if kind == 0 {
                    break;
                }
                let value = reader.u32("variable table")?;
                if kind == ARRAY {
                    size = size.saturating_mul(value);
                } else {
                    element = value;
                }
            }
            let size = size.saturating_mul(element);
            let class = reader.u32("variable table")?;
            reader.u32("variable table")?;
            let address = reader.u32("variable table")?;
            let convention = reader.u32("variable table")?;
            variables.push(Variable {
                name,
                class,
                address,
                size,
                convention,
            });
        }
        let memory_size = reader.u32("variable table")?;

        let count = reader.u32("function table")?;
        let mut functions = Vec::new();
        for _ in 0..count {
            let name = reader.name("function table")?;
            let id = reader.u32("function table")?;
            reader.u32("function table")?;
            let offset = reader.u32("function table")?;
            functions.push(Function { name, id, offset });
        }

        let count = reader.u32("label table")?;
        let mut labels = Vec::new();
        for _ in 0..count {
            let name = reader.name("label table")?;
            let offset = reader.u32("label table")?;
            labels.push(Label { name, offset });
        }

        let data = reader.sized("VM_DATA")?.to_vec();
        let code = reader.sized("VM_CODE")?.to_vec();

        let count = reader.u32("message index")?;
        let mut message_index = Vec::new();
        for _ in 0..count {
            let start = reader.u32("message index")?;
            let len = reader.u32("message index")?;
            message_index.push(start..start + len);
        }
        let messages = reader.sized("message table")?.to_vec();

        if reader.at != bytes.len() {
            return Err(Error::TrailingBytes);
        }
        Ok(Self {
            variables,
            memory_size,
            functions,
            labels,
            data,
            code,
            message_index,
            messages,
        })
    }

    /// Writes a variable's type chain as one element of its whole size, and the words `parse` skips as 0.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut out = Writer(Vec::new());
        out.len(self.variables.len())?;
        for variable in &self.variables {
            out.name(&variable.name)?;
            out.words(&[
                ELEMENT,
                variable.size,
                0,
                variable.class,
                0,
                variable.address,
                variable.convention,
            ]);
        }
        out.words(&[self.memory_size]);
        out.len(self.functions.len())?;
        for function in &self.functions {
            out.name(&function.name)?;
            out.words(&[function.id, 0, function.offset]);
        }
        out.len(self.labels.len())?;
        for label in &self.labels {
            out.name(&label.name)?;
            out.words(&[label.offset]);
        }
        out.sized(&self.data)?;
        out.sized(&self.code)?;
        out.len(self.message_index.len())?;
        for range in &self.message_index {
            out.words(&[range.start, range.end - range.start]);
        }
        out.sized(&self.messages)?;
        Ok(out.0)
    }

    #[must_use]
    pub fn function(&self, name: &str) -> Option<&Function> {
        self.functions.iter().find(|function| function.name == name)
    }

    #[must_use]
    pub fn variable(&self, name: &str) -> Option<&Variable> {
        self.variables.iter().find(|variable| variable.name == name)
    }

    #[must_use]
    pub fn data_utf16(&self, offset: u32) -> Option<Vec<u16>> {
        let tail = self.data.get(usize::try_from(offset).ok()?..)?;
        let units = units_le(tail).take_while(|&unit| unit != 0).collect();
        Some(units)
    }

    #[must_use]
    pub fn message_utf16(&self, index: u32) -> Option<Vec<u16>> {
        let range = self.message_index.get(usize::try_from(index).ok()?)?;
        let bytes = self
            .messages
            .get(usize::try_from(range.start).ok()?..usize::try_from(range.end).ok()?)?;
        Some(units_le(bytes).collect())
    }
}

fn units_le(bytes: &[u8]) -> impl Iterator<Item = u16> + '_ {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
}

struct Writer(Vec<u8>);

impl Writer {
    fn words(&mut self, words: &[u32]) {
        self.0
            .extend(words.iter().flat_map(|word| word.to_le_bytes()));
    }

    fn len(&mut self, len: usize) -> Result<(), String> {
        let len = u32::try_from(len).map_err(|_| "exec.dat: a section passes 4 GiB")?;
        self.words(&[len]);
        Ok(())
    }

    fn sized(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.len(bytes.len())?;
        self.0.extend_from_slice(bytes);
        Ok(())
    }

    fn name(&mut self, name: &str) -> Result<(), String> {
        let bytes: Vec<u8> = name
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let len = u32::try_from(bytes.len()).map_err(|_| "exec.dat: a name passes 4 GiB")?;
        self.words(&[len | UTF16]);
        self.0.extend_from_slice(&bytes);
        Ok(())
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize, section: &'static str) -> Result<&'a [u8], Error> {
        let end = self.at.checked_add(len).ok_or(Error::Truncated(section))?;
        let bytes = self
            .bytes
            .get(self.at..end)
            .ok_or(Error::Truncated(section))?;
        self.at = end;
        Ok(bytes)
    }

    fn u32(&mut self, section: &'static str) -> Result<u32, Error> {
        let bytes = self.take(4, section)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn sized(&mut self, section: &'static str) -> Result<&'a [u8], Error> {
        let len = self.u32(section)?;
        self.take(len as usize, section)
    }

    fn name(&mut self, section: &'static str) -> Result<String, Error> {
        let len = self.u32(section)?;
        let bytes = self.take((len & !UTF16) as usize, section)?;
        if len & UTF16 == 0 {
            let text = bytes.split(|&byte| byte == 0).next().unwrap_or_default();
            return Ok(String::from_utf8_lossy(text).into_owned());
        }
        let units: Vec<u16> = units_le(bytes).take_while(|&unit| unit != 0).collect();
        Ok(String::from_utf16_lossy(&units))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> Vec<u8> {
        let mut bytes: Vec<u8> = text
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let len = u32::try_from(bytes.len()).unwrap() | 0x8000_0000;
        bytes.splice(0..0, len.to_le_bytes());
        bytes
    }

    fn words(values: &[u32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    #[test]
    fn parses_every_section_in_order() {
        let mut file = words(&[1]);
        file.extend(name("malie"));
        file.extend(words(&[18, 128, 6, 4, 0, 0, 0, 0x10, 1, 0x20]));
        file.extend(words(&[1]));
        file.extend(name("tag"));
        file.extend(words(&[35, 0, 0, 1]));
        file.extend(name("start"));
        file.extend(words(&[6, 2]));
        file.extend([0x11, 0x22]);
        file.extend(words(&[1]));
        file.extend([0x0e]);
        file.extend(words(&[1, 0, 4, 4]));
        file.extend([b'a', 0, 0, 0]);

        let exec = Exec::parse(&file).unwrap();
        assert_eq!(
            exec.variables,
            [Variable {
                name: "malie".into(),
                class: 0,
                address: 0x10,
                size: 512,
                convention: 1,
            }]
        );
        assert_eq!(exec.memory_size, 0x20);
        assert!(exec.function("tag").unwrap().is_native());
        assert_eq!(exec.labels[0].offset, 6);
        assert_eq!(exec.data, [0x11, 0x22]);
        assert_eq!(exec.code, [0x0e]);
        assert_eq!(exec.message_utf16(0).unwrap(), [u16::from(b'a'), 0]);
        assert_eq!(Exec::parse(&exec.to_bytes().unwrap()).unwrap(), exec);
    }

    #[test]
    fn rejects_a_short_file() {
        assert_eq!(
            Exec::parse(&words(&[2])),
            Err(Error::Truncated("variable table"))
        );
    }
}
