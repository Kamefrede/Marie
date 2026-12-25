//! Screen and story SVGs: the subset of the PC engine's dialect that the game's files use.
//!
//! `<defs>` content is kept for lookup and never drawn in place. An image or rect with a transform or animated
//! children reads as a group holding the bare element, so every animation is in a group or a `<use>`. A group still
//! open at the end of the file closes there, which the 18+ title's file needs.

use crate::svg::{attribute, colour};
use crate::tf::{self, Transform};

#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub size: [f32; 2],
    pub nodes: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: Option<String>,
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
        /// The file's `Add` filter, a screen blend.
        add: bool,
    },
    Use {
        href: String,
        transform: Transform,
        /// Its opacity animations replace it once they begin.
        opacity: f32,
        animations: Vec<Node>,
        add: bool,
    },
    Group {
        transform: Transform,
        opacity: f32,
        children: Vec<Node>,
    },
    Rect {
        rect: [f32; 4],
        fill: [u8; 4],
        opacity: f32,
    },
    /// Replaces the group's own opacity.
    Opacity(Animate),
    /// Applied after the group's transform when `sum`, in place of it otherwise.
    Translate { x: Animate, y: Animate, sum: bool },
    /// Plays once the picture's clock passes `begin` seconds.
    Audio { href: String, begin: f32 },
    /// Applied after the group's own transform.
    Scale(Animate),
    Button {
        rect: [f32; 4],
        states: Vec<(&'static str, String)>,
        /// The pad's focus reaches it, in document order.
        tabstop: bool,
    },
    /// `ui:richtext` or `ui:textedit`: a text box the engine fills. The colour is `None` when the file writes
    /// `color=''`.
    Text {
        rect: [f32; 4],
        colour: Option<[u8; 4]>,
        /// In the file's own units.
        size: u32,
        edit: bool,
        tabstop: bool,
    },
    Scrollbar {
        rect: [f32; 4],
        min: f32,
        max: f32,
        page: f32,
        bar: f32,
        knobs: Vec<(&'static str, String)>,
        tabstop: bool,
    },
    /// A box the engine fills.
    Custom { rect: [f32; 4] },
}

/// `key_times` are fractions of `dur`.
#[derive(Debug, Clone, PartialEq)]
pub struct Animate {
    /// In seconds.
    pub dur: f32,
    pub key_times: Vec<f32>,
    pub values: Vec<f32>,
    /// Otherwise the last value holds.
    pub repeat: bool,
    /// In seconds. Until then the attribute keeps its own value.
    pub begin: f32,
    pub calc: Calc,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Calc {
    Linear,
    Discrete,
    /// One cubic Bezier `x1 y1 x2 y2` per interval.
    Spline(Vec<[f32; 4]>),
}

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

#[must_use]
pub fn split_query(name: &str) -> (&str, Option<&str>) {
    name.split_once('?')
        .map_or((name, None), |(file, query)| (file, Some(query)))
}

/// The PC game writes nothing for a name the query lacks. Here the name stays as written.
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
                "g" | "image" | "rect" => close_group(&mut open)?,
                _ => {}
            }
            continue;
        }
        // Only a `<defs>`'s own children are marked, because what they hold is drawn whenever they are.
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
            "g" if empty => push(&mut open, group(body, Vec::new())?),
            "g" => open.push((Some((body, defined)), Vec::new())),
            "image" | "rect" if !empty => {
                open.push((Some((body, defined)), vec![bare(leaf(name, body)?)]));
            }
            "image" | "rect" if attribute(body, "transform").is_some() => {
                push(&mut open, group(body, vec![bare(leaf(name, body)?)])?);
            }
            "image" | "rect" | "ui:button" => push(&mut open, leaf(name, body)?),
            "ui:custom" => push(&mut open, Kind::Custom { rect: rect(body)? }),
            "ui:scrollbar" => push(&mut open, scrollbar(body)?),
            "ui:textedit" if empty => push(&mut open, rich_text(body, true)?),
            "ui:richtext" => {
                push(&mut open, rich_text(body, false)?);
                skipping = (!empty).then_some((name, 1));
            }
            "a:audio" => push(&mut open, audio(body)?),
            "animate" if empty && attribute(body, "attributeName") == Some("opacity") => {
                push(&mut open, Kind::Opacity(animate(body)?));
            }
            "animateTransform" if attribute(body, "type") == Some("scale") => {
                push(&mut open, Kind::Scale(animate(body)?));
            }
            "animateTransform" if attribute(body, "type") == Some("translate") => {
                push(&mut open, translate(body)?);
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

fn use_element<'t>(body: &str, rest: &'t str, empty: bool) -> Result<(Kind, &'t str), String> {
    let (animations, after) = if empty {
        (Vec::new(), rest)
    } else {
        let (content, tail) = rest.split_once("</use>").ok_or("a use never closed")?;
        let animations = content
            .split('<')
            .skip(1)
            .map(|tag| tag.split('>').next().unwrap_or(tag).trim_end_matches('/'))
            .filter_map(|tag| use_animation(tag).transpose())
            .map(|kind| {
                kind.map(|kind| Node {
                    id: None,
                    defined: false,
                    kind,
                })
            })
            .collect::<Result<_, _>>()?;
        (animations, tail)
    };
    let kind = Kind::Use {
        href: attribute(body, "xlink:href")
            .ok_or("a use without xlink:href")?
            .to_owned(),
        transform: transform(body)?,
        opacity: number_or(body, "opacity", 1.0)?,
        animations,
        add: attribute(body, "filter") == Some("url(#Add)"),
    };
    Ok((kind, after))
}

fn use_animation(tag: &str) -> Result<Option<Kind>, String> {
    let name = tag.split_whitespace().next().unwrap_or("");
    let kind = match (name, attribute(tag, "type")) {
        ("animate", _) => Kind::Opacity(opacity_animate(tag)?),
        ("animateTransform", Some("translate")) => translate(tag)?,
        ("animateTransform", Some("scale")) => Kind::Scale(animate(tag)?),
        _ => return Ok(None),
    };
    Ok(Some(kind))
}

fn rich_text(body: &str, edit: bool) -> Result<Kind, String> {
    let written = attribute(body, "color")
        .ok_or("a ui:richtext without a colour")?
        .trim();
    let text_colour = if written.is_empty() {
        None
    } else {
        Some(colour(written).ok_or("a ui:richtext with an unreadable colour")?)
    };
    let size = attribute(body, "fontsize")
        .ok_or("a ui:richtext without a fontsize")?
        .trim()
        .parse()
        .map_err(|_| "a ui:richtext with an unreadable fontsize")?;
    Ok(Kind::Text {
        rect: rect(body)?,
        colour: text_colour,
        size,
        edit,
        tabstop: attribute(body, "tabstop") == Some("true"),
    })
}

fn audio(body: &str) -> Result<Kind, String> {
    let href = attribute(body, "xlink:href")
        .or_else(|| attribute(body, "href"))
        .ok_or("an a:audio without href")?;
    Ok(Kind::Audio {
        href: href.to_owned(),
        begin: seconds(body, "begin")?,
    })
}

fn bare(kind: Kind) -> Node {
    let kind = match kind {
        Kind::Image {
            href, rect, add, ..
        } => Kind::Image {
            href,
            rect,
            opacity: 1.0,
            add,
        },
        Kind::Rect { rect, fill, .. } => Kind::Rect {
            rect,
            fill,
            opacity: 1.0,
        },
        other => other,
    };
    Node {
        id: None,
        defined: false,
        kind,
    }
}

/// `m:plugin`, `m:fps` and `m:frame` are not read: the PC game ignores them and plays a cell group's `<animate>`s.
fn group(body: &str, children: Vec<Node>) -> Result<Kind, String> {
    Ok(Kind::Group {
        transform: transform(body)?,
        opacity: number_or(body, "opacity", 1.0)?,
        children,
    })
}

fn leaf(name: &str, body: &str) -> Result<Kind, String> {
    if name == "rect" {
        // The PC game draws an empty fill as opaque black. An absent or unreadable fill draws nothing.
        let fill = match attribute(body, "fill").map(str::trim) {
            Some("") => [0, 0, 0, 255],
            fill => fill.and_then(colour).unwrap_or([0; 4]),
        };
        return Ok(Kind::Rect {
            rect: rect(body)?,
            fill,
            opacity: number_or(body, "opacity", 1.0)?,
        });
    }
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
        tabstop: attribute(body, "tabstop") == Some("true"),
    })
}

fn opacity_animate(body: &str) -> Result<Animate, String> {
    if attribute(body, "attributeName") != Some("opacity") {
        return Err("an <animate> not on opacity".to_owned());
    }
    animate(body)
}

fn animate(body: &str) -> Result<Animate, String> {
    let values = numbers(body, "values")?;
    with_values(body, values)
}

/// Each value is `x,y` or `x y`. A lone `x` moves along x only.
fn translate(body: &str) -> Result<Kind, String> {
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for value in attribute(body, "values")
        .ok_or("an <animateTransform> without values")?
        .split(';')
    {
        let mut pair = value
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|part| !part.is_empty())
            .map(|part| {
                part.parse::<f32>()
                    .map_err(|_| format!("translate {value:?} is not a number pair"))
            });
        xs.push(pair.next().unwrap_or(Ok(0.0))?);
        ys.push(pair.next().unwrap_or(Ok(0.0))?);
    }
    Ok(Kind::Translate {
        x: with_values(body, xs)?,
        y: with_values(body, ys)?,
        sum: attribute(body, "additive") == Some("sum"),
    })
}

/// Key times default to even steps, as in SVG.
fn with_values(body: &str, values: Vec<f32>) -> Result<Animate, String> {
    if values.is_empty() {
        return Err("an <animate> without values".to_owned());
    }
    let discrete = attribute(body, "calcMode") == Some("discrete");
    let key_times = if attribute(body, "keyTimes").is_some() {
        numbers(body, "keyTimes")?
    } else {
        let steps = if discrete {
            values.len()
        } else {
            values.len() - 1
        }
        .max(1);
        (0..values.len())
            .map(|step| to_f32(step) / to_f32(steps))
            .collect()
    };
    if key_times.len() != values.len() {
        return Err("an <animate> whose keyTimes and values differ in length".to_owned());
    }
    let calc = match attribute(body, "calcMode") {
        Some("discrete") => Calc::Discrete,
        Some("spline") => Calc::Spline(splines(body)?),
        _ => Calc::Linear,
    };
    let indefinite = |name| attribute(body, name) == Some("indefinite");
    Ok(Animate {
        dur: seconds(body, "dur")?,
        key_times,
        values,
        repeat: indefinite("repeatDur") || indefinite("repeatCount"),
        begin: seconds(body, "begin")?,
        calc,
    })
}

#[allow(clippy::cast_precision_loss, reason = "a handful of animation steps")]
const fn to_f32(count: usize) -> f32 {
    count as f32
}

fn numbers(body: &str, name: &str) -> Result<Vec<f32>, String> {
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
}

fn splines(body: &str) -> Result<Vec<[f32; 4]>, String> {
    let list = attribute(body, "keySplines").ok_or("a spline <animate> without keySplines")?;
    list.split(';')
        .map(|spline| {
            let points: Vec<f32> = spline
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|part| !part.is_empty())
                .map(str::parse)
                .collect::<Result<_, _>>()
                .map_err(|_| format!("keySpline {spline:?} is not four numbers"))?;
            <[f32; 4]>::try_from(points)
                .map_err(|_| format!("keySpline {spline:?} is not four numbers"))
        })
        .collect()
}

fn seconds(body: &str, name: &str) -> Result<f32, String> {
    let Some(value) = attribute(body, name) else {
        return Ok(0.0);
    };
    let value = value.trim();
    let (number, unit) = value
        .strip_suffix("ms")
        .map_or_else(|| (value.trim_end_matches('s'), 1.0), |ms| (ms, 0.001));
    number
        .parse::<f32>()
        .map(|number| number * unit)
        .map_err(|_| format!("{name} {value:?} is not a clock value"))
}

fn close_group(open: &mut Group<'_>) -> Result<(), String> {
    let Some((Some((body, defined)), children)) = open.pop() else {
        return Err("a </g> with no open group".to_owned());
    };
    let node = Node {
        id: attribute(body, "id").map(str::to_owned),
        defined,
        kind: group(body, children)?,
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
    tf::parse(0, list).map_err(|_| format!("transform {list:?} not read"))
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

fn scrollbar(body: &str) -> Result<Kind, String> {
    Ok(Kind::Scrollbar {
        rect: rect(body)?,
        min: number_or(body, "min", 0.0)?,
        max: number_or(body, "max", 0.0)?,
        page: number_or(body, "page", 1.0)?,
        bar: number_or(body, "bar", 0.0)?,
        knobs: ["slider-normal", "slider-focus", "slider-over"]
            .into_iter()
            .filter_map(|state| Some((state, attribute(body, state)?.to_owned())))
            .collect(),
        tabstop: attribute(body, "tabstop") == Some("true"),
    })
}

fn rect(body: &str) -> Result<[f32; 4], String> {
    Ok([
        number_or(body, "x", 0.0)?,
        number_or(body, "y", 0.0)?,
        number_or(body, "width", 0.0)?,
        number_or(body, "height", 0.0)?,
    ])
}

/// In seconds. Animations that repeat do not count.
#[must_use]
pub fn animations_end(nodes: &[Node]) -> f32 {
    let end = |animate: &Animate| {
        if animate.repeat {
            0.0
        } else {
            animate.begin + animate.dur
        }
    };
    nodes
        .iter()
        .map(|node| match &node.kind {
            Kind::Opacity(animate) | Kind::Scale(animate) => end(animate),
            Kind::Translate { x, .. } => end(x),
            Kind::Group { children, .. } => animations_end(children),
            Kind::Use { animations, .. } => animations_end(animations),
            _ => 0.0,
        })
        .fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::{Animate, Calc, Kind, bind, find, parse, split_query};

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
                tabstop: false,
            }
        );
        let Kind::Group { children, .. } = &find(&screen.nodes, "a_over").unwrap().kind else {
            panic!("a group");
        };
        assert_eq!(children.len(), 2);
        let Kind::Use { animations, .. } = &children[1].kind else {
            panic!("a use");
        };
        assert_eq!(
            animations.first().map(|node| &node.kind),
            Some(&Kind::Opacity(Animate {
                dur: 0.2,
                key_times: vec![0.0, 1.0],
                values: vec![0.0, 1.0],
                repeat: false,
                begin: 0.0,
                calc: Calc::Linear,
            }))
        );
    }

    #[test]
    fn an_empty_text_colour_is_none_and_an_unreadable_one_fails() {
        let svg = |colour: &str| {
            format!(
                "<svg width='10' height='10'><ui:richtext id='t' x='1' y='2' width='3' height='4' fontsize='21 ' color='{colour}'/></svg>"
            )
        };
        let screen = parse(&svg("")).unwrap();
        assert_eq!(
            find(&screen.nodes, "t").map(|node| &node.kind),
            Some(&Kind::Text {
                rect: [1.0, 2.0, 3.0, 4.0],
                colour: None,
                size: 21,
                edit: false,
                tabstop: false,
            })
        );
        assert!(parse(&svg("not a colour")).is_err());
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
