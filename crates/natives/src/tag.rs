//! Splits a tag string such as `<cg src='a' time='500ms'>` into its name and attributes, quotes removed.

pub fn parse(text: &str) -> (&str, Vec<(&str, &str)>) {
    let inner = text.trim().trim_start_matches('<').trim_end_matches('>');
    let (name, mut rest) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
    let mut attrs = Vec::new();
    while let Some((key, tail)) = rest.split_once('=') {
        let tail = tail.trim_start();
        let Some(quote) = tail.chars().next().filter(|&c| c == '\'' || c == '"') else {
            break;
        };
        let Some((value, after)) = tail[1..].split_once(quote) else {
            break;
        };
        attrs.push((key.trim(), value));
        rest = after;
    }
    (name, attrs)
}

/// A `time=` value in milliseconds: `700ms`, or a bare number, read as milliseconds (architecture §3.4). Anything
/// else reads as 0, a cut.
pub fn millis(value: &str) -> u32 {
    value.trim().trim_end_matches("ms").parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn splits_name_and_quoted_attributes() {
        assert_eq!(
            super::parse("<layer id=\"bg\" src=\"<param src='m'>\" time='0'>"),
            (
                "layer",
                vec![("id", "bg"), ("src", "<param src='m'>"), ("time", "0")]
            )
        );
        assert_eq!(super::parse("<layerclear>"), ("layerclear", vec![]));
    }

    #[test]
    fn reads_durations() {
        assert_eq!(super::millis("700ms"), 700);
        assert_eq!(super::millis("250"), 250);
        assert_eq!(super::millis("1s"), 0);
    }
}
