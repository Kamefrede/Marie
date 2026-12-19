//! A screen SVG resolved to what one frame shows.
//!
//! The result lists each picture with its place in the screen's root units, its
//! opacity and blend, bottom first. Each `ui:button` shows the group its current state names (`off` when the state has
//! no group of its own). The groups a button's states name sit in the page, not in `<defs>`, in `title.svg`; they draw
//! only through their button, as a slider's knobs leave the page (`research/system-screens.md`, "Knobs"). Drawing the pictures is the platform's: they are DZIs it loads like any other.

use format::screen::{Animate, Kind, Node, Screen, find};
use format::tf::Transform;

#[derive(Clone, Debug, PartialEq)]
pub struct Placed<'a> {
    /// The picture's href as written, `./name.png` for `name.dzi`.
    pub href: &'a str,
    /// Left, top, right, bottom in the root's units.
    pub rect: [f32; 4],
    pub opacity: f32,
    /// The `Add` filter: a screen blend over what lies below.
    pub add: bool,
}

/// What `screen` shows with each button in `state(button id)`.
///
/// The state is an attribute name such as `off_focus`, with the seconds since the button entered it. A state's `<animate>`s run from that entry (**assumed**: the SVG's `begin='0'`
/// read as the moment the state group shows; not traced on the PC).
#[must_use]
pub fn resolve(screen: &Screen, state: impl Fn(&str) -> (&'static str, f32)) -> Vec<Placed<'_>> {
    let mut walk = Walk {
        all: &screen.nodes,
        states: Vec::new(),
        state: &state,
        placed: Vec::new(),
    };
    walk.collect_states(&screen.nodes);
    walk.nodes(&screen.nodes, Transform::IDENTITY, 1.0, 0.0);
    walk.placed
}

struct Walk<'s, 'a, F> {
    all: &'a [Node],
    /// The ids a button state names: drawn only by their button.
    states: Vec<&'a str>,
    state: &'s F,
    placed: Vec<Placed<'a>>,
}

impl<'a, F: Fn(&str) -> (&'static str, f32)> Walk<'_, 'a, F> {
    fn collect_states(&mut self, nodes: &'a [Node]) {
        for node in nodes {
            match &node.kind {
                Kind::Button { states, .. } => self
                    .states
                    .extend(states.iter().filter_map(|(_, href)| href.strip_prefix('#'))),
                Kind::Group { children, .. } => self.collect_states(children),
                Kind::Image { .. } | Kind::Use { .. } | Kind::Scale(_) => {}
            }
        }
    }

    fn nodes(&mut self, nodes: &'a [Node], at: Transform, opacity: f32, clock: f32) {
        let shown: Vec<&Node> = nodes
            .iter()
            .filter(|node| {
                !node.defined
                    && !node
                        .id
                        .as_deref()
                        .is_some_and(|id| self.states.contains(&id))
            })
            .collect();
        for node in shown {
            self.node(node, at, opacity, clock);
        }
    }

    fn node(&mut self, node: &'a Node, at: Transform, opacity: f32, clock: f32) {
        let all = self.all;
        let target = |href: &str| href.strip_prefix('#').and_then(|id| find(all, id));
        match &node.kind {
            Kind::Image {
                href,
                rect: [x, y, width, height],
                opacity: own,
                add,
            } => {
                let [left, top] = apply(at, [*x, *y]);
                let [right, bottom] = apply(at, [x + width, y + height]);
                self.placed.push(Placed {
                    href,
                    rect: [left, top, right, bottom],
                    opacity: opacity * own,
                    add: *add,
                });
            }
            Kind::Use {
                href,
                transform,
                animate,
            } => {
                let own = animate
                    .as_ref()
                    .map_or(1.0, |animate| value(animate, clock));
                if let Some(used) = target(href) {
                    self.node(used, then(at, *transform), opacity * own, clock);
                }
            }
            Kind::Group {
                transform,
                opacity: own,
                children,
            } => {
                let grown = children.iter().find_map(|child| match &child.kind {
                    Kind::Scale(animate) => Some(value(animate, clock)),
                    _ => None,
                });
                let scale = grown.map_or(Transform::IDENTITY, |grown| Transform {
                    scale: [grown; 2],
                    offset: [0.0; 2],
                });
                let inner = then(then(at, *transform), scale);
                self.nodes(children, inner, opacity * own, clock);
            }
            Kind::Scale(_) => {}
            Kind::Button { states, .. } => {
                let (wanted, since) = (self.state)(node.id.as_deref().unwrap_or_default());
                let shown = states
                    .iter()
                    .find(|(name, _)| *name == wanted)
                    .or_else(|| states.iter().find(|(name, _)| *name == "off"));
                if let Some(used) = shown.and_then(|(_, href)| target(href)) {
                    self.node(used, at, opacity, since);
                }
            }
        }
    }
}

/// `animate`'s value `seconds` after it began.
fn value(animate: &Animate, seconds: f32) -> f32 {
    let last = animate.values.last().copied().unwrap_or(1.0);
    if animate.dur <= 0.0 {
        return last;
    }
    let mut progress = seconds / animate.dur;
    if animate.repeat {
        progress = progress.fract();
    } else if progress >= 1.0 {
        return last;
    }
    let keys = animate.key_times.iter().zip(&animate.values);
    let mut before = (0.0, animate.values.first().copied().unwrap_or(1.0));
    for (&key, &to) in keys {
        if progress <= key {
            let (from_key, from) = before;
            let span = key - from_key;
            let along = if span > 0.0 {
                (progress - from_key) / span
            } else {
                1.0
            };
            return (to - from).mul_add(along, from);
        }
        before = (key, to);
    }
    last
}

/// `outer` applied after `inner`.
const fn then(outer: Transform, inner: Transform) -> Transform {
    Transform {
        scale: [
            outer.scale[0] * inner.scale[0],
            outer.scale[1] * inner.scale[1],
        ],
        offset: apply(outer, inner.offset),
    }
}

const fn apply(transform: Transform, [x, y]: [f32; 2]) -> [f32; 2] {
    [
        transform.scale[0].mul_add(x, transform.offset[0]),
        transform.scale[1].mul_add(y, transform.offset[1]),
    ]
}

#[cfg(test)]
mod tests {
    use super::{Placed, resolve};

    const SCREEN: &str = "<svg width='640px' height='360px'>
        <g transform='scale(0.5)'>
        <image id='frame' x='0' y='0' width='1280' height='720' xlink:href='./frame.png'/>
        <defs>
          <image id='a_n' x='10' y='20' width='30' height='40' xlink:href='./a_n.png'/>
          <image id='a_o' x='10' y='20' width='30' height='40' xlink:href='./a_o.png' filter='url(#Add)'/>
        </defs>
        <g id='a' opacity='0.5'>
          <g id='a_normal'><use xlink:href='#a_n'/></g>
          <g id='a_focus'><use xlink:href='#a_n'/><use xlink:href='#a_o'/></g>
          <ui:button id='a_btn' x='12' y='21' width='26' height='38' off='#a_normal' off_focus='#a_focus'/>
        </g>";

    const ANIMATED: &str = "<svg width='640px' height='360px'>
        <defs>
          <image id='a_n' x='0' y='0' width='8' height='8' xlink:href='./a_n.png'/>
          <image id='a_o' x='0' y='0' width='8' height='8' xlink:href='./a_o.png' filter='url(#Add)'/>
        </defs>
        <g id='a'>
          <defs><g id='a_f'><use xlink:href='#a_o'>
            <animate attributeName='opacity' begin='0' dur='1' keyTimes='0;0.5;1' values='1;0;1' repeatDur='indefinite'/>
          </use></g></defs>
          <g id='a_over'><use xlink:href='#a_n'/><use xlink:href='#a_o'>
            <animate attributeName='opacity' begin='0' dur='0.2' keyTimes='0;1' values='0;1' fill='freeze'/>
          </use></g>
          <g id='a_focus'><use xlink:href='#a_n'/><use xlink:href='#a_f'/></g>
          <ui:button id='a_btn' x='0' y='0' width='8' height='8' off_focus='#a_focus' off_over='#a_over'/>
        </g>
        </svg>";

    #[test]
    fn a_button_shows_its_state_group_through_the_scale_wrapper() {
        let screen = format::screen::parse(SCREEN).unwrap();
        let frame = Placed {
            href: "./frame.png",
            rect: [0.0, 0.0, 640.0, 360.0],
            opacity: 1.0,
            add: false,
        };
        let a = |href, add| Placed {
            href,
            rect: [5.0, 10.0, 20.0, 30.0],
            opacity: 0.5,
            add,
        };
        assert_eq!(
            resolve(&screen, |_| ("off", 0.0)),
            vec![frame.clone(), a("./a_n.png", false)]
        );
        assert_eq!(
            resolve(&screen, |id| if id == "a_btn" {
                ("off_focus", 0.0)
            } else {
                ("off", 0.0)
            }),
            vec![frame, a("./a_n.png", false), a("./a_o.png", true)]
        );
        assert_eq!(resolve(&screen, |_| ("off_over", 0.0)).len(), 2);
    }

    #[test]
    fn an_over_scale_grows_its_group_about_the_translated_centre() {
        let screen = format::screen::parse(
            "<svg width='16px' height='16px'>
            <ui:button id='a_btn' x='0' y='0' width='8' height='8' off='#a_over'/>
            <g id='a_over' transform='translate(4,4)'>
              <animateTransform attributeName='transform' type='scale' begin='0' dur='1' keyTimes='0;1' values='1;2' fill='freeze' additive='sum'/>
              <g transform='translate(-4,-4)'>
                <image x='0' y='0' width='8' height='8' xlink:href='./a.png'/>
              </g>
            </g>
            </svg>",
        )
        .unwrap();
        let rect = |seconds| resolve(&screen, |_| ("off", seconds))[0].rect;
        assert_eq!(rect(0.0), [0.0, 0.0, 8.0, 8.0]);
        assert_eq!(rect(0.5), [-2.0, -2.0, 10.0, 10.0]);
        assert_eq!(rect(3.0), [-4.0, -4.0, 12.0, 12.0]);
    }

    #[test]
    fn a_focus_blink_and_an_over_fade_follow_their_animates() {
        let screen = format::screen::parse(ANIMATED).unwrap();
        let glow = |state, seconds| {
            resolve(&screen, |_| (state, seconds))
                .iter()
                .find(|placed| placed.add)
                .map(|placed| placed.opacity)
        };
        assert_eq!(glow("off_focus", 0.0), Some(1.0));
        assert_eq!(glow("off_focus", 0.25), Some(0.5));
        assert_eq!(glow("off_focus", 0.5), Some(0.0));
        assert_eq!(glow("off_focus", 1.75), Some(0.5));
        assert_eq!(glow("off_over", 0.0), Some(0.0));
        assert_eq!(glow("off_over", 0.1), Some(0.5));
        assert_eq!(glow("off_over", 3.0), Some(1.0));
    }
}
