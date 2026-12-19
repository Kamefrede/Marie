//! The PC engine's global save, as `tools global-save` writes it.
//!
//! A u32 record count, then per record a u32 name length in bytes (top bit set for
//! UTF-16), the name with its NUL, a u32 value size and the value, all little-endian.

const UTF16_NAME: u32 = 0x8000_0000;

/// The 4-byte value of record `name`, if the save holds one.
///
/// # Errors
/// When the save ends inside a record.
pub fn value(save: &[u8], name: &str) -> Result<Option<u32>, String> {
    let mut rest = save;
    let count = word(&mut rest)?;
    for _ in 0..count {
        let name_len = word(&mut rest)?;
        let units: Vec<u16> = take(&mut rest, (name_len & !UTF16_NAME) as usize)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|&unit| unit != 0)
            .collect();
        let value_len = word(&mut rest)? as usize;
        let value = take(&mut rest, value_len)?;
        if name_len & UTF16_NAME != 0 && String::from_utf16_lossy(&units) == name {
            return Ok(<[u8; 4]>::try_from(value).ok().map(u32::from_le_bytes));
        }
    }
    Ok(None)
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
    use super::value;

    #[test]
    fn finds_g_pro_after_g_ex() {
        let record = |name: &str, value: u32| {
            let name: Vec<u8> = name
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            let len = u32::try_from(name.len()).unwrap() | 0x8000_0000;
            [
                len.to_le_bytes().as_slice(),
                &name,
                &4u32.to_le_bytes(),
                &value.to_le_bytes(),
            ]
            .concat()
        };
        let save = [
            2u32.to_le_bytes().to_vec(),
            record("g_ex", 1),
            record("g_pro", 1),
        ]
        .concat();
        assert_eq!(value(&save, "g_pro"), Ok(Some(1)));
        assert_eq!(value(&save, "g_xx"), Ok(None));
        assert!(value(&save[..save.len() - 1], "g_pro").is_err());
    }
}
