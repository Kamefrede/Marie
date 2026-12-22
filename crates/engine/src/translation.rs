//! `data/system/translation.csv` (data4): the PC's table of box prompts.
//!
//! One `key,English` row per line, the key in Shift-JIS with every CR, LF, tab and space dropped (research/screens.md,
//! "Where a box's prompt comes from"). marie finds a row by its key's FNV-1a 64, so no game text sits in the code.

pub const PATH: &str = "data/system/translation.csv";
/// The key of the title's End prompt (row 14).
pub const END: u64 = 0x2405_66da_0f30_4e86;

/// The English of the row whose key hashes to `key`, if the table has it.
#[must_use]
pub fn english(table: &[u8], key: u64) -> Option<&str> {
    table.split(|&byte| byte == b'\n').find_map(|line| {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let comma = line.iter().position(|&byte| byte == b',')?;
        let (row_key, text) = line.split_at(comma);
        (trace::fnv1a64(row_key) == key).then(|| std::str::from_utf8(&text[1..]).ok())?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &[u8] = b"\x82\xa0,First\r\n\x82\xa2\x82\xa4,Second, with a comma\r\n";

    #[test]
    fn a_row_is_found_by_its_keys_hash() {
        assert_eq!(english(TABLE, trace::fnv1a64(b"\x82\xa0")), Some("First"));
        assert_eq!(
            english(TABLE, trace::fnv1a64(b"\x82\xa2\x82\xa4")),
            Some("Second, with a comma")
        );
    }

    #[test]
    fn an_unknown_key_finds_nothing() {
        assert_eq!(english(TABLE, END), None);
        assert_eq!(english(b"", END), None);
    }
}
