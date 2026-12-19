//! Screen SVGs: the subset of the PC system screens' dialect that `screen/title/title.svg` uses.
//!
//! The dialect is in `research/system-screens.md`. Groups with a transform and opacity, `<image>` pictures (a `.png` href standing for the `.dzi` of the same
//! name), `<use>` of an id, and `ui:button` hit boxes naming a group per state. `<defs>` content is kept for lookup
//! and never drawn in place. A `<use>`'s opacity `<animate>` is kept; filters and scripts are skipped; an open group at
//! the end of the file closes there, as the 18+ title's scale wrapper needs.

use crate::svg::attribute;
use crate::tf::{Frame, Transform};

#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    /// The root's declared `width`/`height`, `px` dropped.
    pub size: [f32; 2],
    pub nodes: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: Option<String>,
    /// Inside `<defs>`: found by id, never drawn in place.
    pub defined: bool,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// `rect` is x, y, width, height in the parent's units.
    Image {
        href: String,
        rect: [f32; 4],
        opacity: f32,
        /// `filter='url(#Add)'`: the file's `Add` filter, a screen blend.
        add: bool,
    },
    /// Draws the node `href` (`#id`) names, placed by its own `transform` alone.
    Use {
        href: String,
        transform: Transform,
        animate: Option<Animate>,
    },
    Group {
        transform: Transform,
        opacity: f32,
        children: Vec<Node>,
    },
    /// An `<animateTransform type='scale' additive='sum'>` in a group: the group's scale over time, after its own
    /// transform. It draws nothing.
    Scale(Animate),
    /// `ui:button`: the hit box and each state attribute (`off`, `off_focus`, ...) with the `#id` it shows.
    Button {
        rect: [f32; 4],
        states: Vec<(&'static str, String)>,
    },
}

/// An `<animate attributeName='opacity'>` or a scale `<animateTransform>`: `values` at `key_times` (fractions of `dur`), linear between them.
#[derive(Debug, Clone, PartialEq)]
pub struct Animate {
    /// Seconds.
    pub dur: f32,
    pub key_times: Vec<f32>,
    pub values: Vec<f32>,
    /// `repeatDur='indefinite'`; otherwise the last value holds (`fill='freeze'`).
    pub repeat: bool,
}

/// The first element of `nodes`, at any depth, with id `id`.
#[must_use]
pub fn find<'s>(nodes: &'s [Node], id: &str) -> Option<&'s Node> {
    nodes.iter().find_map(|node| {
        if node.id.as_deref() == Some(id) {
            return Some(node);
        }
        match &node.kind {
            Kind::Group { children, .. } => find(children, id),
            _ => None,
        }
    })
}

/// Splits a picture name such as `dead1?id=02&color=black` into the file name and its query.
#[must_use]
pub fn split_query(name: &str) -> (&str, Option<&str>) {
    name.split_once('?')
        .map_or((name, None), |(file, query)| (file, Some(query)))
}

/// `text` with each `{$name}` replaced by the value `query` (`name=value` pairs joined by `&`) gives `name`.
///
/// The binding is **assumed** from the template pictures' shapes (`{$id}`, `{$color}`, ...); the PC's picture lookup was
/// not read. A placeholder the query does not name stays as written.
#[must_use]
pub fn bind(text: &str, query: &str) -> String {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .fold(text.to_owned(), |text, (name, value)| {
            text.replace(&format!("{{${name}}}"), value)
        })
}

/// Each open group's attributes and inside-`<defs>` flag, with its children so far. The bottom entry is the document.
type Group<'a> = Vec<(Option<(&'a str, bool)>, Vec<Node>)>;

const STATES: [&str; 10] = [
    "on",
    "off",
    "on_focus",
    "off_focus",
    "on_over",
    "off_over",
    "on_focusover",
    "off_focusover",
    "off_out",
    "off_focusout",
];

/// Reads a screen.
///
/// # Errors
/// What is malformed: a tag never closed, a number or transform that does not parse.
pub fn parse(text: &str) -> Result<Screen, String> {
    let mut size = None;
    let mut open: Group<'_> = vec![(None, Vec::new())];
    let mut defs = 0_usize;
    // Depth of an element whose content is skipped (filter, animate, script), with its name.
    let mut skipping: Option<(&str, usize)> = None;
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        if let Some(tail) = rest.strip_prefix("!--") {
            rest = tail.split_once("-->").ok_or("a comment never closed")?.1;
            continue;
        }
        let end = rest.find('>').ok_or("a tag never closed")?;
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        let closing = tag.strip_prefix('/');
        let empty = tag.ends_with('/');
        let body = closing.unwrap_or(tag).trim_end_matches('/');
        let name = body.split_whitespace().next().unwrap_or("");
        if let Some((skipped, depth)) = &mut skipping {
            if name == *skipped {
                if closing.is_some() {
                    *depth -= 1;
                } else if !empty {
                    *depth += 1;
                }
            }
            if *depth == 0 {
                skipping = None;
            }
            continue;
        }
        if closing.is_some() {
            match name {
                "defs" => defs = defs.saturating_sub(1),
                "g" => close_group(&mut open)?,
                _ => {}
            }
            continue;
        }
        // Only a `<defs>`'s own children are marked; what they hold draws whenever they do.
        let inside_defined = open
            .last()
            .is_some_and(|(group, _)| group.is_some_and(|(_, defined)| defined));
        let defined = defs > 0 && !inside_defined;
        let id = attribute(body, "id").map(str::to_owned);
        let push = |open: &mut Group<'_>, kind: Kind| {
            if let Some((_, nodes)) = open.last_mut() {
                nodes.push(Node {
                    id: id.clone(),
                    defined,
                    kind,
                });
            }
        };
        match name {
            "svg" => size = Some([length(body, "width")?, length(body, "height")?]),
            "defs" if !empty => defs += 1,
            "g" if empty => push(
                &mut open,
                Kind::Group {
                    transform: transform(body)?,
                    opacity: number_or(body, "opacity", 1.0)?,
                    children: Vec::new(),
                },
            ),
            "g" => open.push((Some((body, defined)), Vec::new())),
            "image" | "ui:button" => push(&mut open, leaf(name, body)?),
            "animateTransform" if attribute(body, "type") == Some("scale") => {
                push(&mut open, Kind::Scale(animate(body)?));
            }
            "use" => {
                let (kind, after) = use_element(body, rest, empty)?;
                rest = after;
                push(&mut open, kind);
            }
            _ if !empty => skipping = Some((name, 1)),
            _ => {}
        }
    }
    while open.len() > 1 {
        close_group(&mut open)?;
    }
    let size = size.ok_or("no <svg> root")?;
    let nodes = open.pop().map_or_else(Vec::new, |(_, nodes)| nodes);
    Ok(Screen { size, nodes })
}

/// A `<use>` and the text after it: its own `</use>` and `<animate>` when it is not empty.
fn use_element<'t>(body: &str, rest: &'t str, empty: bool) -> Result<(Kind, &'t str), String> {
    let (animate, after) = if empty {
        (None, rest)
    } else {
        let (content, tail) = rest.split_once("</use>").ok_or("a use never closed")?;
        let animate = content
            .find("<animate ")
            .map(|at| {
                let tag = &content[at + 1..];
                opacity_animate(tag.split('>').next().unwrap_or(tag))
            })
            .transpose()?;
        (animate, tail)
    };
    let kind = Kind::Use {
        href: attribute(body, "xlink:href")
            .ok_or("a use without xlink:href")?
            .to_owned(),
        transform: transform(body)?,
        animate,
    };
    Ok((kind, after))
}

/// An `<image>` or `ui:button`.
fn leaf(name: &str, body: &str) -> Result<Kind, String> {
    if name == "image" {
        return Ok(Kind::Image {
            href: attribute(body, "xlink:href")
                .ok_or("an image without xlink:href")?
                .to_owned(),
            rect: rect(body)?,
            opacity: number_or(body, "opacity", 1.0)?,
            add: attribute(body, "filter") == Some("url(#Add)"),
        });
    }
    Ok(Kind::Button {
        rect: rect(body)?,
        states: STATES
            .into_iter()
            .filter_map(|state| Some((state, attribute(body, state)?.to_owned())))
            .collect(),
    })
}

fn opacity_animate(body: &str) -> Result<Animate, String> {
    if attribute(body, "attributeName") != Some("opacity") {
        return Err("an <animate> not on opacity".to_owned());
    }
    animate(body)
}

fn animate(body: &str) -> Result<Animate, String> {
    let list = |name| -> Result<Vec<f32>, String> {
        attribute(body, name)
            .ok_or_else(|| format!("an <animate> without {name}"))?
            .split(';')
            .map(|value| {
                value
                    .trim()
                    .parse()
                    .map_err(|_| format!("{name} {value:?} is not a number"))
            })
            .collect()
    };
    let (key_times, values) = (list("keyTimes")?, list("values")?);
    if key_times.len() != values.len() || values.is_empty() {
        return Err("an <animate> whose keyTimes and values differ in length".to_owned());
    }
    Ok(Animate {
        dur: number_or(body, "dur", 0.0)?,
        key_times,
        values,
        repeat: attribute(body, "repeatDur") == Some("indefinite"),
    })
}

fn close_group(open: &mut Group<'_>) -> Result<(), String> {
    let Some((Some((body, defined)), children)) = open.pop() else {
        return Err("a </g> with no open group".to_owned());
    };
    let node = Node {
        id: attribute(body, "id").map(str::to_owned),
        defined,
        kind: Kind::Group {
            transform: transform(body)?,
            opacity: number_or(body, "opacity", 1.0)?,
            children,
        },
    };
    if let Some((_, nodes)) = open.last_mut() {
        nodes.push(node);
    }
    Ok(())
}

fn transform(body: &str) -> Result<Transform, String> {
    let Some(list) = attribute(body, "transform") else {
        return Ok(Transform::IDENTITY);
    };
    match Frame::parse(0, list) {
        Ok(Frame::Affine(transform)) => Ok(transform),
        _ => Err(format!("transform {list:?} not read")),
    }
}

fn number_or(body: &str, name: &str, default: f32) -> Result<f32, String> {
    attribute(body, name).map_or(Ok(default), |value| {
        value
            .trim()
            .parse()
            .map_err(|_| format!("{name} {value:?} is not a number"))
    })
}

fn length(body: &str, name: &str) -> Result<f32, String> {
    let value = attribute(body, name).ok_or_else(|| format!("the root has no {name}"))?;
    value
        .trim()
        .trim_end_matches("px")
        .parse()
        .map_err(|_| format!("{name} {value:?} is not a length"))
}

fn rect(body: &str) -> Result<[f32; 4], String> {
    Ok([
        number_or(body, "x", 0.0)?,
        number_or(body, "y", 0.0)?,
        number_or(body, "width", 0.0)?,
        number_or(body, "height", 0.0)?,
    ])
}

#[cfg(test)]
mod tests {
    use super::{Animate, Kind, bind, find, parse, split_query};

    const SCREEN: &str = "<svg width='640px' height='360px' xmlns:ui=''>
        <defs><filter id='Add'><feBlend mode='screen'/></filter></defs>
        <g transform='scale(0.8)'>
        <image id='frame' x='0' y='0' width='1280' height='720' xlink:href='./frame.png' opacity='1'/>
        <defs>
          <image id='a_n' x='10' y='20' width='30' height='40' xlink:href='./a_n.png'/>
          <image id='a_o' x='10' y='20' width='30' height='40' xlink:href='./a_o.png' filter='url(#Add)'/>
          <g id='a_f'><use xlink:href='#a_o'/></g>
        </defs>
        <!-- a comment with <tags> -->
        <g id='a'>
          <g id='a_normal'><use xlink:href='#a_n'/></g>
          <g id='a_over'><use xlink:href='#a_n'/><use xlink:href='#a_o'><animate attributeName='opacity' begin='0' dur='0.2' keyTimes='0;1' values='0;1' fill='freeze'/></use></g>
          <ui:button id='a_btn' x='12' y='21' width='26' height='38' off='#a_normal' off_over='#a_over'/>
        </g>";

    #[test]
    fn reads_the_title_dialect_with_an_open_scale_wrapper() {
        let screen = parse(SCREEN).unwrap();
        assert_eq!(screen.size, [640.0, 360.0]);
        let [wrapper] = screen.nodes.as_slice() else {
            panic!("one top group: {:?}", screen.nodes);
        };
        let Kind::Group {
            transform,
            children,
            ..
        } = &wrapper.kind
        else {
            panic!("a group");
        };
        assert_eq!(transform.scale, [0.8, 0.8]);
        assert_eq!(children.len(), 5);
        let Kind::Group { children, .. } = &find(&screen.nodes, "a_f").unwrap().kind else {
            panic!("a group");
        };
        assert!(!children[0].defined);
        let a_o = find(&screen.nodes, "a_o").unwrap();
        assert!(a_o.defined);
        assert!(matches!(a_o.kind, Kind::Image { add: true, .. }));
        let button = find(&screen.nodes, "a_btn").unwrap();
        assert_eq!(
            button.kind,
            Kind::Button {
                rect: [12.0, 21.0, 26.0, 38.0],
                states: vec![
                    ("off", "#a_normal".to_owned()),
                    ("off_over", "#a_over".to_owned())
                ],
            }
        );
        let Kind::Group { children, .. } = &find(&screen.nodes, "a_over").unwrap().kind else {
            panic!("a group");
        };
        assert_eq!(children.len(), 2);
        let Kind::Use { animate, .. } = &children[1].kind else {
            panic!("a use");
        };
        assert_eq!(
            animate.as_ref(),
            Some(&Animate {
                dur: 0.2,
                key_times: vec![0.0, 1.0],
                values: vec![0.0, 1.0],
                repeat: false,
            })
        );
    }

    #[test]
    fn a_query_fills_the_template_placeholders_it_names() {
        let (file, query) = split_query("close?color=black&x=12");
        assert_eq!(file, "close");
        let text = "<rect fill='{$color}' x='{$x}' y='{$y}'/>";
        assert_eq!(
            bind(text, query.unwrap()),
            "<rect fill='black' x='12' y='{$y}'/>"
        );
        assert_eq!(split_query("noise"), ("noise", None));
    }
}
