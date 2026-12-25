//! The PC's table of box prompts: one `key,English` row a line, the key in Shift-JIS. A row is found by its key's
//! FNV-1a 64, so no game text sits in the code.

pub const PATH: &str = "data/system/translation.csv";
pub const END: u64 = 0x2405_66da_0f30_4e86;
pub const OVERWRITE: u64 = 0xa554_7ef2_d4a8_67d1;
pub const QUICK_SAVED: u64 = 0x6e16_9951_29b0_cb28;
pub const QUICK_LOAD: u64 = 0x3eb4_fadf_0b72_c409;
pub const COMMENT: u64 = 0x0d9a_aa31_153e_c9f1;
pub const NEXT_CHOICE: u64 = 0xb734_b804_32ae_486a;
/// Only the English holds this mark: the Japanese key pads the number to three digits.
pub const SLOT_NUMBER: &str = "%d";

#[must_use]
pub fn english(table: &[u8], key: u64) -> Option<&str> {
    table.split(|&byte| byte == b'\n').find_map(|line| {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let comma = line.iter().position(|&byte| byte == b',')?;
        let (row_key, text) = line.split_at(comma);
        (trace::fnv1a64(&bare(row_key)) == key).then(|| std::str::from_utf8(&text[1..]).ok())?
    })
}

/// The PC compares keys without these. No Shift-JIS trail byte is one of them.
fn bare(key: &[u8]) -> Vec<u8> {
    key.iter()
        .copied()
        .filter(|byte| !b"\r\n\t ".contains(byte))
        .collect()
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
    fn a_keys_spaces_do_not_count() {
        let table = b"\x82\xa0 \x82\xa2,Spaced\r\n";
        let key = trace::fnv1a64(b"\x82\xa0\x82\xa2");
        assert_eq!(english(table, key), Some("Spaced"));
    }

    #[test]
    fn an_unknown_key_finds_nothing() {
        assert_eq!(english(TABLE, END), None);
        assert_eq!(english(b"", END), None);
    }
}
