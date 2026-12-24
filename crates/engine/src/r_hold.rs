//! An input script's R hold, the skip button held as the pad holds it: `<frame> r down` and `<frame> r up`.

use crate::Input;

/// What a press of R sends: the skip button, standing in for the PC's Shift+Ctrl, and a paged screen's next page. Each
/// screen takes only the input it knows, and the reader only the first.
pub const R_PRESS: [Input; 2] = [Input::Skip, Input::PageNext];

/// Splits `text` into its R lines, as (frame, down) pairs, and its other lines, left for `Input::parse_script`.
///
/// # Errors
/// When an R line's frame is not a number.
pub fn split(text: &str) -> Result<(String, Vec<(u64, bool)>), String> {
    let mut rest = String::new();
    let mut holds = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let down = match words.as_slice() {
            [_, "r", "down"] => true,
            [_, "r", "up"] => false,
            _ => {
                rest.push_str(line);
                rest.push('\n');
                continue;
            }
        };
        let frame = words[0]
            .parse()
            .map_err(|_| format!("not an input line: {line}"))?;
        holds.push((frame, down));
    }
    Ok((rest, holds))
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn r_lines_leave_the_other_inputs_in_order() {
        let (rest, holds) = split("10 confirm\n20 r down\n80 r up\n90 confirm\n").unwrap();
        assert_eq!(rest, "10 confirm\n90 confirm\n");
        assert_eq!(holds, [(20, true), (80, false)]);
    }

    #[test]
    fn an_r_line_without_a_frame_is_an_error() {
        assert!(split("soon r down\n").is_err());
    }
}
