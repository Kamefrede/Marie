//! `data/system/translation.csv` (data4): the PC's table of box prompts.
//!
//! One `key,English` row per line, the key in Shift-JIS; the PC compares keys without their spaces (research/screens.md,
//! "Where a box's prompt comes from"). marie finds a row by its key's FNV-1a 64, so no game text sits in the code.

pub const PATH: &str = "data/system/translation.csv";
/// The key of the title's End prompt (row 14).
pub const END: u64 = 0x2405_66da_0f30_4e86;
/// The key of the Save screen's overwrite prompt (row 2), which names the slot at [`SLOT_NUMBER`]: the PC looks the
/// text up, then prints the number into it (`0x4efde5`-`0x4efdfa`).
pub const OVERWRITE: u64 = 0xa554_7ef2_d4a8_67d1;
/// The key of the menu's quick save notice (row 3): the literal `0x7665e4` the PC's save code hands its `mb_yes` box
/// (site `0x628138`).
pub const QUICK_SAVED: u64 = 0x6e16_9951_29b0_cb28;
/// The key of the menu's quick load question (row 5): the literal `0x76988c` of its `mb_yesno` box (`0x64ef00`).
pub const QUICK_LOAD: u64 = 0x3eb4_fadf_0b72_c409;
/// The key of the notice the menu's quick load shows when its slot's file is missing (row 4): literal `0x7698a8`.
pub const QUICK_MISSING: u64 = 0x8b5b_0bea_ca80_6ac6;
/// The key of the save comment box's prompt (row 36): the literal `0x719180` the PC's `0x4ef9a0` hands its
/// `mb_input` box.
pub const COMMENT: u64 = 0x0d9a_aa31_153e_c9f1;
/// `SkipMode` `auto`'s question before the jump to the next choice: the exe's literal at `0x76993c` (`0x64f507`).
pub const NEXT_CHOICE: u64 = 0xb734_b804_32ae_486a;
/// The English's own mark: the Japanese key pads the number to three digits, the English does not.
pub const SLOT_NUMBER: &str = "%d";

/// The English of the row whose key hashes to `key`, if the table has it.
#[must_use]
pub fn english(table: &[u8], key: u64) -> Option<&str> {
    table.split(|&byte| byte == b'\n').find_map(|line| {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let comma = line.iter().position(|&byte| byte == b',')?;
        let (row_key, text) = line.split_at(comma);
        (trace::fnv1a64(&bare(row_key)) == key).then(|| std::str::from_utf8(&text[1..]).ok())?
    })
}

/// `key` as the PC compares it (`0x4fe880`): no CR, LF, tab or space. No Shift-JIS trail byte is one of these.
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
