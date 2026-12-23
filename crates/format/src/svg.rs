//! Picture SVGs, which the PC looks up before `.dzi`.
//!
//! `data4`'s picture SVGs seen so far are one solid rectangle (`white`, `black`) or a wrapper that places one sibling
//! `.dzi` under a group transform.

use crate::tf::{self, Transform};

#[derive(Debug, Clone, PartialEq)]
pub enum Picture<'a> {
    /// The first `<rect>`'s fill, opaque, over `rect` (`[x0, y0, x1, y1]` in user units) on a `canvas`-sized page.
    Fill {
        colour: [u8; 4],
        canvas: [f32; 2],
        rect: [f32; 4],
    },
    /// One `<image>` on a `canvas`-sized page, scaled evenly by `scale` then moved by `offset` (its own `x`/`y`
    /// folded in). `size` is the image's own `width` and `height`, when it has both: the box its picture fills.
    Image {
        canvas: [f32; 2],
        href: &'a str,
        scale: f32,
        offset: [f32; 2],
        size: Option<[f32; 2]>,
    },
}

/// Whether story picture SVG `text` is a story SVG rather than a [`picture`] shape.
///
/// It is when [`picture`] does not read it, or when it animates or is a template: [`picture`] reads a first
/// `<rect>`'s fill, so an animated page starting with a white rect would otherwise read as a flat fill.
#[must_use]
pub fn story(text: &str) -> bool {
    picture(text.as_bytes(), Transform::IDENTITY).is_none()
        || text.contains("<animate")
        || text.contains("{$")
}

/// Reads either shape, the `<image>` carrying `framing` as its own `transform` (the PC writes a picture's `.tf` line
/// there); anything else, such as a page of several images, is `None`.
#[must_use]
pub fn picture(bytes: &[u8], framing: Transform) -> Option<Picture<'_>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let svg = element(text, "svg")?;
    let canvas = [
        attribute(svg, "width")?.parse().ok()?,
        attribute(svg, "height")?.parse().ok()?,
    ];
    if let Some(rect) = element(text, "rect") {
        let at = |name| attribute(rect, name).map_or(Some(0.0), |value| value.parse::<f32>().ok());
        let [x, y] = [at("x")?, at("y")?];
        let [width, height]: [f32; 2] = [
            attribute(rect, "width")?.parse().ok()?,
            attribute(rect, "height")?.parse().ok()?,
        ];
        return Some(Picture::Fill {
            colour: colour(attribute(rect, "fill")?.trim())?,
            canvas,
            rect: [x, y, x + width, y + height],
        });
    }
    let image = element(text, "image")?;
    if text.matches("<image").count() > 1 {
        return None;
    }
    let group = match element(text, "g").and_then(|group| attribute(group, "transform")) {
        Some(list) => tf::parse(0, list).ok()?,
        None => Transform::IDENTITY,
    };
    let at = |name| attribute(image, name).map_or(Some(0.0), |value| value.parse::<f32>().ok());
    let position = [at("x")?, at("y")?];
    let size = match (attribute(image, "width"), attribute(image, "height")) {
        (Some(width), Some(height)) => Some([width.parse().ok()?, height.parse().ok()?]),
        _ => None,
    };
    let [scale, scale_y] = [0, 1].map(|axis| group.scale[axis] * framing.scale[axis]);
    if (scale - scale_y).abs() > f32::EPSILON {
        return None;
    }
    let offset = [0, 1].map(|axis| {
        let framed = framing.scale[axis].mul_add(position[axis], framing.offset[axis]);
        group.scale[axis].mul_add(framed, group.offset[axis])
    });
    Some(Picture::Image {
        canvas,
        href: attribute(image, "xlink:href")?,
        scale,
        offset,
        size,
    })
}

/// Story SVG `text` with `framing` as the `transform` of its element with id `image`.
///
/// The PC writes a picture's 16:9 `.tf` line there verbatim, so a line it reads as identity, a rejected one included,
/// still replaces the element's own `transform`; without a sidecar (`None`) or such an element it frames nothing.
/// Written first, the attribute overrides any `transform` the element already has.
#[must_use]
pub fn framed(text: String, framing: Option<Transform>) -> String {
    let Some(framing) = framing else {
        return text;
    };
    let mut from = 0;
    while let Some(open) = text[from..].find('<') {
        let start = from + open + 1;
        let Some(len) = text[start..].find('>') else {
            break;
        };
        let tag = &text[start..start + len];
        if attribute(tag, "id") == Some("image") {
            let at = start + tag.find(char::is_whitespace).unwrap_or(tag.len());
            let Transform { scale, offset } = framing;
            let list = format!(
                "translate({} {}) scale({} {})",
                offset[0], offset[1], scale[0], scale[1]
            );
            return format!("{} transform='{list}'{}", &text[..at], &text[at..]);
        }
        from = start + len;
    }
    text
}

/// The attribute text of the first `<name …>` element.
fn element<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = text;
    loop {
        let start = rest.find('<')? + 1;
        rest = &rest[start..];
        let Some(tail) = rest.strip_prefix(name) else {
            continue;
        };
        if tail.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            return Some(&tail[..tail.find('>')?]);
        }
    }
}

pub(crate) fn attribute<'a>(element: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = element;
    while let Some(at) = rest.find(name) {
        let mut before = rest[..at].chars().rev();
        let separated = match before.next() {
            Some(c) if c.is_whitespace() => true,
            // The effect SVGs write `keySplines='0 .75 .25 1'keyTimes='0;1'`: a closing quote ends the previous attribute.
            Some('\'' | '"') => before.next().is_some_and(|c| c != '='),
            _ => false,
        };
        rest = &rest[at + name.len()..];
        if !separated {
            continue;
        }
        let Some(tail) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let tail = tail.trim_start();
        let quote = tail.chars().next().filter(|&c| c == '"' || c == '\'')?;
        let (value, _) = tail[1..].split_once(quote)?;
        return Some(value);
    }
    None
}

pub(crate) fn colour(value: &str) -> Option<[u8; 4]> {
    match value {
        "black" => return Some([0, 0, 0, 255]),
        "white" => return Some([255, 255, 255, 255]),
        "red" => return Some([255, 0, 0, 255]),
        _ => {}
    }
    let hex = value.strip_prefix('#')?;
    let digits: Vec<u8> = hex
        .chars()
        .map(|c| c.to_digit(16).and_then(|d| u8::try_from(d).ok()))
        .collect::<Option<_>>()?;
    match *digits.as_slice() {
        [r, g, b] => Some([r * 17, g * 17, b * 17, 255]),
        [r1, r0, g1, g0, b1, b0] => Some([r1 * 16 + r0, g1 * 16 + g0, b1 * 16 + b0, 255]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Picture, Transform, framed, picture};

    #[test]
    fn reads_a_rect_fill_with_its_box() {
        // data4's only one-rect picture SVGs, `black` and `white`, are this shape (moving-7 rects.txt).
        let svg = |rect: &str| format!("<svg width='800' height='600'>{rect}</svg>");
        assert_eq!(
            picture(
                svg(r#"<rect x="0" y="0" width="800" height="600" fill="white"/>"#).as_bytes(),
                Transform::IDENTITY
            ),
            Some(Picture::Fill {
                colour: [255; 4],
                canvas: [800.0, 600.0],
                rect: [0.0, 0.0, 800.0, 600.0],
            })
        );
        assert_eq!(
            picture(
                svg("<rect fill = '#102030' y='10' width='40' height='20'/>").as_bytes(),
                Transform::IDENTITY
            ),
            Some(Picture::Fill {
                colour: [0x10, 0x20, 0x30, 255],
                canvas: [800.0, 600.0],
                rect: [0.0, 10.0, 40.0, 30.0],
            })
        );
        assert_eq!(
            picture(
                svg("<rect width='1' height='1' stroke-fill='red'/>").as_bytes(),
                Transform::IDENTITY
            ),
            None
        );
        assert_eq!(
            picture(
                svg("<rect width='100%' height='100%' fill='#fff'/>").as_bytes(),
                Transform::IDENTITY
            ),
            None,
            "no picture SVG in the archives sizes its rect in %, so its rule is unmeasured"
        );
        assert_eq!(
            picture(
                svg("<image xlink:href='a.png'/><image xlink:href='b.png'/>").as_bytes(),
                Transform::IDENTITY
            ),
            None
        );
    }

    #[test]
    fn reads_a_wrapped_image() {
        let svg = "<svg width='800' height='600'><defs><filter id='Add'><feBlend mode='screen'/></filter></defs>\
                   <g transform='scale(0.5) translate(4 0)'><image id='image' x='2' y='6' width='1600' \
                   height='1200' xlink:href='./p.dzi'/></g></svg>";
        assert_eq!(
            picture(svg.as_bytes(), Transform::IDENTITY),
            Some(Picture::Image {
                canvas: [800.0, 600.0],
                href: "./p.dzi",
                scale: 0.5,
                offset: [3.0, 3.0],
                size: Some([1600.0, 1200.0]),
            })
        );
    }

    /// The PC writes a picture's 16:9 `.tf` line onto its `<image>`, inside the wrapper's group: in DZI pixels.
    #[test]
    fn frames_the_image_inside_the_group() {
        let svg = "<svg width='800' height='600'><g transform='scale(0.5) translate(4 0)'><image id='image' x='2' \
                   y='6' xlink:href='./p.dzi'/></g></svg>";
        let framing = Transform {
            scale: [2.0, 2.0],
            offset: [0.0, 48.0],
        };
        assert_eq!(
            picture(svg.as_bytes(), framing),
            Some(Picture::Image {
                canvas: [800.0, 600.0],
                href: "./p.dzi",
                scale: 1.0,
                offset: [4.0, 30.0],
                size: None,
            })
        );
    }

    /// dead0.svg's shape: the PC moves the group with id `image`, not the page's `<rect>` before it.
    #[test]
    fn frames_the_story_group_with_id_image() {
        let story =
            "<svg width='800' height='600'><rect id='' fill=''/><g id='image'><animate/></g></svg>";
        let framing = Transform {
            scale: [0.9, 0.9],
            offset: [40.0, 50.0],
        };
        assert_eq!(
            framed(story.to_owned(), Some(framing)),
            "<svg width='800' height='600'><rect id='' fill=''/><g transform='translate(40 50) scale(0.9 0.9)' \
             id='image'><animate/></g></svg>"
        );
        let unframed = "<svg width='800' height='600'><g id='1'><image id='2'/></g></svg>";
        assert_eq!(framed(unframed.to_owned(), Some(framing)), unframed);
        assert_eq!(framed(story.to_owned(), None), story);
    }

    /// A rejected `.tf` line reads as identity, and the PC still writes it over the element's own `transform`.
    #[test]
    fn a_rejected_line_resets_the_story_element() {
        let story =
            "<svg width='800' height='600'><g id='image' transform='translate(5 7)'/></svg>";
        let framing = crate::tf::parse(0, "translate(0 42) position(1 2 3)").ok();
        let reset = framed(story.to_owned(), framing);
        let element = reset.split_once("<g").map(|(_, element)| element).unwrap();
        assert_eq!(
            super::attribute(element, "transform"),
            Some("translate(0 0) scale(1 1)")
        );
    }
}
