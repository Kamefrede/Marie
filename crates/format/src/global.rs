//! The PC engine's global save, `global.dat`.
//!
//! A u32 record count, then per record a u32 name length in bytes (top bit set for UTF-16, else the system code page),
//! the name with its NUL, a u32 value size and the value, all little-endian.

const UTF16_NAME: u32 = 0x8000_0000;

/// One record: a global variable's name and its bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Record<'a> {
    pub name: String,
    pub value: &'a [u8],
}

/// Every record, in file order.
///
/// # Errors
/// When the save ends inside a record.
pub fn records(save: &[u8]) -> Result<Vec<Record<'_>>, String> {
    let mut rest = save;
    let count = word(&mut rest)?;
    let mut records = Vec::new();
    for _ in 0..count {
        let name_len = word(&mut rest)?;
        let name_bytes = take(&mut rest, (name_len & !UTF16_NAME) as usize)?;
        let name = if name_len & UTF16_NAME == 0 {
            let text = name_bytes
                .split(|&byte| byte == 0)
                .next()
                .unwrap_or_default();
            String::from_utf8_lossy(text).into_owned()
        } else {
            let units: Vec<u16> = name_bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .take_while(|&unit| unit != 0)
                .collect();
            String::from_utf16_lossy(&units)
        };
        let value_len = word(&mut rest)? as usize;
        let value = take(&mut rest, value_len)?;
        records.push(Record { name, value });
    }
    Ok(records)
}

fn take<'a>(rest: &mut &'a [u8], len: usize) -> Result<&'a [u8], String> {
    let (head, tail) = rest
        .split_at_checked(len)
        .ok_or("the global save ends inside a record")?;
    *rest = tail;
    Ok(head)
}

fn word(rest: &mut &[u8]) -> Result<u32, String> {
    let bytes = take(rest, 4)?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

#[cfg(test)]
mod tests {
    use super::{Record, records};

    #[test]
    fn reads_every_record_in_order() {
        let record = |name: &str, value: &[u8]| {
            let name: Vec<u8> = name
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            let len = u32::try_from(name.len()).unwrap() | 0x8000_0000;
            let value_len = u32::try_from(value.len()).unwrap();
            [
                len.to_le_bytes().as_slice(),
                &name,
                &value_len.to_le_bytes(),
                value,
            ]
            .concat()
        };
        let save = [
            2u32.to_le_bytes().to_vec(),
            record("g_ex", &1u32.to_le_bytes()),
            record("path", &[7; 8]),
        ]
        .concat();
        assert_eq!(
            records(&save),
            Ok(vec![
                Record {
                    name: "g_ex".into(),
                    value: &[1, 0, 0, 0],
                },
                Record {
                    name: "path".into(),
                    value: &[7; 8],
                },
            ])
        );
        assert!(records(&save[..save.len() - 1]).is_err());
    }
}
