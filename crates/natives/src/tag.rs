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

/// A `time=` value in milliseconds: `700ms`, `7s` or `0.35s`, or a bare number, read as milliseconds (architecture
/// §3.4). Anything else reads as 0, a cut.
pub fn millis(value: &str) -> u32 {
    let value = value.trim();
    if let Some(ms) = value.strip_suffix("ms") {
        return ms.parse().unwrap_or(0);
    }
    if let Some(seconds) = value.strip_suffix('s') {
        let seconds: f64 = seconds.parse().unwrap_or(0.0);
        return to_millis(seconds * 1000.0);
    }
    value.parse().unwrap_or(0)
}

/// A time the PC reads as seconds and multiplies by 1000 (`<wait>` at `0x64bbaf`, `<sestop>` at `0x64d000`, both
/// through `0x655dd0`): `0.2` is 200 ms. A `ms` or `s` suffix reads as [`millis`] does.
pub fn seconds(value: &str) -> u32 {
    let value = value.trim();
    if value.ends_with('s') {
        return millis(value);
    }
    value
        .parse::<f64>()
        .map_or(0, |seconds| to_millis(seconds * 1000.0))
}

/// The `key=value` pairs after `?` in a picture-like `src` such as `shake?amp=20&time=0.2`.
pub fn query(src: &str) -> Vec<(&str, &str)> {
    src.split_once('?')
        .map_or("", |(_, query)| query)
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .collect()
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to u32 first"
)]
fn to_millis(ms: f64) -> u32 {
    ms.round().clamp(0.0, f64::from(u32::MAX)) as u32
}

pub fn attr<'a>(attrs: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|&&(name, _)| name == key)
        .map(|&(_, value)| value)
}

/// `x,y` or `x y`; a third (depth) value is ignored.
pub fn point(value: &str) -> Option<[f32; 2]> {
    let mut numbers = value
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(str::parse);
    Some([numbers.next()?.ok()?, numbers.next()?.ok()?])
}

/// The first number of a vector attribute, as the PC's vector reader (`0x655960`) reads `rotate='180'`.
pub fn first_number(value: &str) -> Option<f32> {
    value
        .split(|c: char| c == ',' || c.is_whitespace())
        .find(|part| !part.is_empty())?
        .parse()
        .ok()
}

/// A `<char pl=…>` place as the page x the PC expands it to (`title-start` reference trace: `c` 400, `l` 200,
/// `r` 600). The PC finds the name case-blind (`0x6a0a4c`) among its 15 slots (`0x7bd5f0`), whose x (`0x65e48f`) puts
/// the outer pair `lo` and `ro` off the page at -400 and 1200.
pub fn char_place(place: &str) -> Option<f32> {
    match place.to_ascii_lowercase().as_str() {
        "lo" => Some(-400.0),
        "l" => Some(200.0),
        "c" => Some(400.0),
        "r" => Some(600.0),
        "ro" => Some(1200.0),
        _ => None,
    }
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
    fn places_the_outer_slots_off_the_page_and_reads_any_case() {
        assert_eq!(super::char_place("lo"), Some(-400.0));
        assert_eq!(super::char_place("ro"), Some(1200.0));
        assert_eq!(super::char_place("C"), Some(400.0));
        assert_eq!(super::char_place("lb"), None);
    }

    #[test]
    fn reads_points() {
        assert_eq!(super::point("400,300"), Some([400.0, 300.0]));
        assert_eq!(super::point("360 750"), Some([360.0, 750.0]));
        assert_eq!(super::point("-100"), None);
    }

    #[test]
    fn reads_durations() {
        assert_eq!(super::millis("700ms"), 700);
        assert_eq!(super::millis("250"), 250);
        assert_eq!(super::millis("1s"), 1000);
        assert_eq!(super::millis("0.350000s"), 350);
        assert_eq!(super::millis("0.8"), 0);
        assert_eq!(super::seconds("0.2"), 200);
        assert_eq!(super::seconds("1"), 1000);
        assert_eq!(super::seconds("0ms"), 0);
    }

    #[test]
    fn reads_queries() {
        assert_eq!(
            super::query("shake?amp=20&time=0.2"),
            vec![("amp", "20"), ("time", "0.2")]
        );
        assert_eq!(super::query("shake"), vec![]);
    }
}
