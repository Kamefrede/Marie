//! Message text layout as the PC lays it out (recorder 16's `text_page` records): word tokens, greedy breaks at a
//! wrap width, and justified wrapped lines.
//!
//! Positions are in the PC's 1280x720 widget units on its 25 px layout font,
//! whatever the back buffer: the PC's breaks and positions are identical at 1280x720 and 960x540.

/// One laid-out character: its code point and pen box `[left, top, right, bottom]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    pub code: u32,
    pub pen: [i32; 4],
}

/// The message box the PC lays text into, from its `text_page` rect and `text_wrap` width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub left: i32,
    pub top: i32,
    pub wrap: i32,
    pub line_height: i32,
    pub pitch: i32,
}

/// The prologue's message box: rect `[203, 58, 1071, 667]`, wrap 866, first line top 70, line pitch 37.
pub const MESSAGE: Frame = Frame {
    left: 203,
    top: 70,
    wrap: 866,
    line_height: 25,
    pitch: 37,
};

/// What a message holds once its control codes are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Char(u32),
    /// `\n` or `07 04`: the paragraph ends.
    Newline,
}

fn is_word(code: u32) -> bool {
    char::from_u32(code).is_some_and(|c| c.is_ascii_alphanumeric() || ".'_,\"!?:;".contains(c))
        || (0xC0..=0x2B8).contains(&code)
}

/// The PC tokenizer: a word is a run of word characters, a `-` ends the word it follows, a run of spaces is one
/// token, and any other character is a token of its own.
fn tokens(codes: &[u32]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < codes.len() {
        let first = codes[start];
        let mut end = start + 1;
        if first == u32::from(' ') {
            while end < codes.len() && codes[end] == first {
                end += 1;
            }
        } else if is_word(first) {
            while end < codes.len() && is_word(codes[end]) {
                end += 1;
            }
            if end < codes.len() && codes[end] == u32::from('-') {
                end += 1;
            }
        }
        out.push(start..end);
        start = end;
    }
    out
}

/// Lays `items` into `frame`.
///
/// `width` is a character's pen width in layout pixels: the PC rounds each advance up.
#[must_use]
pub fn layout(items: &[Item], frame: Frame, width: impl Fn(u32) -> i32) -> Vec<Placed> {
    let mut placed = Vec::new();
    let mut top = frame.top;
    for paragraph in items.split(|item| *item == Item::Newline) {
        let codes: Vec<u32> = paragraph
            .iter()
            .filter_map(|item| match *item {
                Item::Char(code) => Some(code),
                Item::Newline => None,
            })
            .collect();
        let tokens = tokens(&codes);
        let token_width = |range: &std::ops::Range<usize>| -> i32 {
            codes[range.clone()].iter().map(|&code| width(code)).sum()
        };
        let is_space = |range: &std::ops::Range<usize>| codes[range.start] == u32::from(' ');
        let mut lines: Vec<std::ops::Range<usize>> = Vec::new();
        let mut first = 0;
        let mut run_width = 0;
        for (index, token) in tokens.iter().enumerate() {
            let token_px = token_width(token);
            if !is_space(token) && index > first && run_width + token_px > frame.wrap {
                lines.push(first..index);
                first = index;
                run_width = 0;
            }
            run_width += token_px;
        }
        if first < tokens.len() || lines.is_empty() {
            lines.push(first..tokens.len());
        }
        let last = lines.len() - 1;
        for (number, line) in lines.iter().enumerate() {
            let line_tokens = &tokens[line.clone()];
            let gap = if number < last && line_tokens.len() > 1 {
                let trailing: i32 = line_tokens
                    .iter()
                    .rev()
                    .take_while(|token| is_space(token))
                    .map(token_width)
                    .sum();
                let natural: i32 = line_tokens.iter().map(token_width).sum::<i32>() - trailing;
                let gaps = i32::try_from(line_tokens.len() - 1).unwrap_or(i32::MAX);
                ((frame.wrap - natural) / gaps).max(0)
            } else {
                0
            };
            let mut x = frame.left;
            for token in line_tokens {
                for &code in &codes[token.clone()] {
                    let right = x + width(code);
                    placed.push(Placed {
                        code,
                        pen: [x, top, right, top + frame.line_height],
                    });
                    x = right;
                }
                x += gap;
            }
            top += frame.pitch;
        }
    }
    placed
}

/// Reads a message's UTF-16 text into items: printable characters and paragraph breaks.
///
/// Ruby readings, voice
/// names and style codes are skipped; their count is returned so a caller can log what the layout does not draw.
#[must_use]
pub fn items(units: &[u16]) -> (Vec<Item>, usize) {
    let mut out = Vec::new();
    let mut skipped = 0;
    let mut chars = char::decode_utf16(units.iter().copied()).map(|c| c.map_or(0xFFFD, u32::from));
    while let Some(code) = chars.next() {
        match code {
            0 => break,
            0x0A => out.push(Item::Newline),
            0x07 => match chars.next() {
                Some(0x04) => out.push(Item::Newline),
                // Voice: a name up to the next NUL.
                Some(0x08) => {
                    skipped += 1;
                    for code in chars.by_ref() {
                        if code == 0 {
                            break;
                        }
                    }
                }
                // Ruby: base text up to `\n`, then the reading up to NUL. The base is drawn.
                Some(0x01) => {
                    skipped += 1;
                    let mut reading = false;
                    for code in chars.by_ref() {
                        match code {
                            0 => break,
                            0x0A => reading = true,
                            code if !reading => out.push(Item::Char(code)),
                            _ => {}
                        }
                    }
                }
                Some(0x02) => {
                    skipped += 1;
                    chars.next();
                }
                _ => skipped += 1,
            },
            0x06 => {
                skipped += 1;
                chars.next();
            }
            code if code < 0x20 => skipped += 1,
            code => out.push(Item::Char(code)),
        }
    }
    (out, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(text: &str) -> Vec<Item> {
        text.chars().map(|c| Item::Char(u32::from(c))).collect()
    }

    #[test]
    fn a_wrapped_line_spreads_its_slack_between_tokens_and_the_last_line_does_not() {
        let frame = Frame {
            left: 0,
            top: 0,
            wrap: 25,
            line_height: 2,
            pitch: 3,
        };
        let placed = layout(&chars("aa bb cc"), frame, |_| 4);
        let lefts: Vec<[i32; 2]> = placed.iter().map(|p| [p.pen[0], p.pen[1]]).collect();
        // Line 1 "aa bb " natural 20 (trailing space aside): slack 5 over 3 gaps = 1 each.
        assert_eq!(
            lefts,
            [
                [0, 0],
                [4, 0],
                [9, 0],
                [14, 0],
                [18, 0],
                [23, 0],
                [0, 3],
                [4, 3]
            ]
        );
    }

    #[test]
    fn hyphens_end_their_word_and_other_symbols_stand_alone() {
        let codes: Vec<u32> = "ab-cd\u{2014}e".chars().map(u32::from).collect();
        assert_eq!(tokens(&codes), [0..3, 3..5, 5..6, 6..7]);
    }
}
