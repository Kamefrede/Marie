//! The filter strings `MALIE_CGFILTER` and `MALIE_CHARFILTER` send, as the PC parses them (`0x50ab40`,
//! research/picture-filters.md).

use gfx::Filter;

/// The colours data4's `col` filters name, from the PC's 143-entry colour table (`0x7be140`), as the hue, lightness
/// and saturation bytes its RGB->HLS conversion (`0x69c8f0`) stores. Evidence: picture-filters-4's `hls.py` output.
const COLOURS: [(&str, [u8; 3]); 13] = [
    ("black", [0, 0, 0]),
    ("crimson", [246, 120, 212]),
    ("darkblue", [170, 69, 255]),
    ("darkred", [0, 69, 255]),
    ("darkslategray", [127, 63, 64]),
    ("darkturquoise", [128, 104, 255]),
    ("firebrick", [0, 105, 173]),
    ("gold", [35, 127, 255]),
    ("gray", [0, 128, 0]),
    ("navy", [170, 64, 255]),
    ("orange", [27, 127, 255]),
    ("red", [0, 127, 255]),
    ("white", [0, 255, 0]),
];

/// What a filter string asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// The empty string.
    Clear,
    Set(Filter),
    /// A kind the port does not draw yet (`blur`), or a string the PC's parser would reject.
    Unknown,
}

/// The setting `text` asks for: empty, `inv [amount]` or `col <name> [amount]`, the amount 100 when absent.
#[must_use]
pub fn parse(text: &str) -> Setting {
    let mut words = text.split_whitespace();
    let filter = match words.next() {
        None => return Setting::Clear,
        Some("inv") => weight(words.next()).map(|weight| Filter::Inv { weight }),
        Some("col") => words.next().and_then(|name| {
            let hls = hls(name);
            weight(words.next()).map(|weight| Filter::Col { weight, hls })
        }),
        Some(_) => None,
    };
    filter.map_or(Setting::Unknown, Setting::Set)
}

/// The PC's `trunc(amount * 255 / 100)` for an amount of 0 to 100, 100 when absent.
fn weight(amount: Option<&str>) -> Option<u8> {
    let amount: u32 = amount.map_or(Ok(100), str::parse).ok()?;
    u8::try_from(amount.checked_mul(255)? / 100).ok()
}

/// The filter as the PC names its filtered picture after the `@`: `inv <amount>` or `col <name> <amount>`, the
/// smallest amount that gives the weight, a colour outside [`COLOURS`] by its bytes.
#[must_use]
pub fn describe(filter: Filter) -> String {
    let amount = |weight: u8| {
        (0..=100)
            .find(|amount| amount * 255 / 100 == u32::from(weight))
            .unwrap_or(100)
    };
    match filter {
        Filter::Inv { weight } => format!("inv {}", amount(weight)),
        Filter::Col { weight, hls } => {
            let name = COLOURS
                .iter()
                .find(|&&(_, bytes)| bytes == hls)
                .map_or_else(|| format!("{hls:?}"), |(name, _)| (*name).to_owned());
            format!("col {name} {}", amount(weight))
        }
    }
}

/// A colour name's bytes, looked up case-insensitively; the PC turns an unknown name into black.
fn hls(name: &str) -> [u8; 3] {
    COLOURS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))
        .map_or([0; 3], |&(_, bytes)| bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_forms_data4_uses() {
        assert_eq!(parse("inv 100"), Setting::Set(Filter::Inv { weight: 255 }));
        assert_eq!(parse("inv"), Setting::Set(Filter::Inv { weight: 255 }));
        assert_eq!(
            parse("col darkslategray 20"),
            Setting::Set(Filter::Col {
                weight: 51,
                hls: [127, 63, 64]
            })
        );
        assert_eq!(
            parse("col DarkRed 15"),
            Setting::Set(Filter::Col {
                weight: 38,
                hls: [0, 69, 255]
            })
        );
        assert_eq!(
            parse("col nosuchcolour 20"),
            Setting::Set(Filter::Col {
                weight: 51,
                hls: [0; 3]
            })
        );
        assert_eq!(parse(""), Setting::Clear);
        assert_eq!(parse("blur 3"), Setting::Unknown);
        assert_eq!(parse("inv 200"), Setting::Unknown);
    }

    #[test]
    fn describes_a_filter_as_the_pc_names_it() {
        for text in [
            "inv 100",
            "col darkslategray 20",
            "col darkred 15",
            "col white 50",
        ] {
            let Setting::Set(filter) = parse(text) else {
                panic!("{text} sets a filter");
            };
            assert_eq!(describe(filter), text);
        }
    }
}
